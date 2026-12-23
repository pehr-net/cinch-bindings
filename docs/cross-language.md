# Cinch across languages: the routes

The Cinch Bindings project, one of our three Cinch projects (the fork's `pehr/projects` branch has the table).

Cinch advances as a language only if what it builds can be called conveniently from Python and
from Rust, and if it can itself call libraries from PyPI and from crates.io (Pehr, 2026-12-22).
Each of those is a **route**. Polishing them is real work, done as dedicated tasks.

| route | what it gives a user | today |
|---|---|---|
| `rust` | a Cinch library a Rust program depends on like a crate | a crate by path, `cinch_arrow::sum(path)`: one Cargo.toml naming the driver's build script and crate root; the exports bound from the manifest by a macro as the crate compiles (project/README.md, "Routes"); `--make-cargo DIR` lays it out for crates.io, the static library prebuilt inside, so its user needs no Cinch compiler ("Publishing to PyPI and crates.io") |
| `python` | a Cinch library a Python program imports like a wheel | `cinch-project --route python` writes a wheel; `import cinch_arrow; cinch_arrow.sum(path)`, the signatures read from the manifest by a fixed loader; `--make-pypi DIR` lays it out as a PyPI project (pyproject.toml from `package.toml`, setuptools building the wheel, auditwheel its manylinux tag) |
| `crates` | a Cinch program calling a crate | `cinch-project --route crates`: the foreign import's symbol is the Rust path; no shim |
| `pypi` | a Cinch program calling a PyPI package | `cinch-project --route pypi`: the symbol is `py:` and the dotted name; CPython embedded, no shim |

`compare.cinch` calls arrow-rs and pyarrow through `crates` and `pypi`, and still through the
hand-written shims of `competitors/` beside them, so the routes are timed against the shims;
cinch-flatbuffers' comparison still uses shims. The benches library mode adds are the first
users of `rust` and `python`. Every route keeps a bench that times Cinch against the library it competes with in
one process, so a route is measured as it is built.

## How a route produces what it needs

**The compiler and the driver read the program's own declarations and produce the artifact when
they run**: its `foreign export`s become a library, an importable module or a crate a build
script links; its `foreign import`s are satisfied from the named crate or package. Nothing writes
source code for a person to own (the maintainers' "configure; never generate code"): no bindgen or
cbindgen output, no `.pyi` or wrapper module emitted to be committed.

This is Pehr's preference, tried first knowing it may not hold. A route that cannot make
progress this way backs off: it records what blocked it (the step, the evidence, what a
generated file would have bought) and proposes the narrowest exception, for Pehr to decide. It
does not adopt a generator on its own.

## Where the compiler work goes

The compiler stays light. Support for the routes is a **Stage 3 build option that builds for
one or all of the named routes**, for example `--route python` or `--route all`; the base build,
with no option, stays the default and unchanged. Surgery the routes need is kept behind that
option, so it never weighs on a build that does not ask for it.

Compiler changes are kept as patches beside the others (the Cinch Patch Series' `stage3/`, the ledger in
its `README.md`) and sent upstream only when Pehr decides, item by item. Our half, the
driver, the shims and the packaging, lives here until a contributor or a second user makes a
repository of its own worth having.

## Library mode on Stage 3

`cinch-project --lib` and `--route` (project/README.md, "Library mode" and "Routes") build a
library from Stage 3's output without a compiler change: nothing in it is generated source,
only data (the exports manifest) and fixed files of the driver (a constructor, the Python
loader, the Rust build script, crate root and macro). It works around four things Stage 3
and its library object do, each of which a `--route` build of the compiler could do instead;
the driver does all four today, so no Stage 3 patch exists for the routes yet:

1. **No library output.** Stage 3 compiles an export-only entry (no `main`) and emits each
   export as a plain C wrapper, but its CLI and the bootstrap crate's pass only link
   executables. The driver skips the pass's link and links the objects itself. Proposed:
   `cinch build --route rust|python` writes `lib<name>.so` and `.a` itself, by the steps
   below.
2. **Nothing starts the runtime without `main`.** The generated `main` calls
   `cinch_reclaim_enable` before any program code; an export-only program emits no `main`
   and nothing else calls it, though the runtime's own comment says "the code generator's
   global constructor calls it". The driver links a constructor that does (`library-init.ll`,
   LLVM IR). Proposed: when a
   program has exports and no `main`, emit the call in `@llvm.global_ctors`.
3. **Symbol names carry `@`** (`data/list.map@RO`), which an ELF linker reads as a symbol
   version, so no global Cinch symbol can be in a shared library's link. The driver merges
   everything and makes every symbol but the exports local first, which is what a Rust
   caller needs anyway. Proposed: under `--route`, give every definition that is not an
   export hidden visibility (or a name without `@`), so the plain link works and the
   merge step is only for keeping a static library's runtime private.
4. **Absolute pointers in `.text`.** Each apply stub in the standard library object carries
   prefix data `<{ i64 MAGIC, i64 ptrtoint @"<name>.tapp" }>`, a magic word and the
   absolute address of the stub's tail-call twin, inside code, so a library built with it
   has text relocations whatever the PIC flags (10,415 stubs; two survive `--gc-sections`
   in cinch-arrow's shared library). The reader is traced: an unknown tail call in that
   object's own code loads the word 16 bytes before the code pointer, compares it with the
   magic, and enters the twin only on a match, taking the ordinary call otherwise (the
   seed's codegen, `stub_def` and the call site that reads it). The object is the pinned
   library-provider seed's (`compiler/pins/library-provider.lock.json`), not Stage 3's,
   and that seed turns the prefix off itself for `--shared` (`tail_apply`), but offers no
   switch for an object. The driver links a copy compiled from the object's own IR with
   both words zero, once per provider object, so the library has no text relocations and
   its shared link needs no `-z notext`; the cost is the ordinary call where the twin was
   entered, which the embed bench measures. Proposed instead: the provider builds a second,
   position-independent object with `tail_apply` off (or with the twin's address stored as a
   32-bit offset from the stub, `R_X86_64_PC32`), which a `--route` build links. That is a
   change to the seed and to the provider's pin, upstream's to make; recorded, unsent.

The routes' bindings are data: the manifest is written by the driver from the declarations
it reads, and each language's loader is one fixed file. Python needs no source per export:
ctypes binds a function from data at import. Rust does: a function a caller names
(`cinch_arrow::sum`) must be an item the compiler sees. The crate's fixed root therefore calls
a procedural macro, part of the driver, that reads the manifest and builds the items inside
the compiler each time the crate compiles. Nothing is written to a file, kept or committed,
and nothing can drift, since every compile reads the manifest again; serde's derive works
the same way. It is code built from data, which "configure; never generate code" guards
against, so it is held as a named exception (below, "The macro"):

- *The step*: binding named Rust functions to a library's exports.
- *The evidence*: Rust cannot name a function from data at run time. The alternatives are an
  `extern` block and wrapper written by hand per export (what the route replaces), or a build
  script writing a `.rs` into `OUT_DIR` for `include!`, a source file on disk nobody owns.
- *What it buys*: `cinch_arrow::sum(path)` with a safe signature and the Cinch type as its
  documentation, from the declaration alone.
- *The exception*: one fixed macro (`project/rust/exports`), expanding only the program's
  own export declarations, at compile time, never written out. The fallback within the rule
  is a generic call (`cinch_arrow::call("sum", ...)`), described in the macro's own comment.

## The macro

Pehr allowed it on 2026-12-23: **a procedural macro may expand a program's own foreign
declarations, inside the compiler, with nothing written to disk.** Two macros hold the
exception, `project/rust/exports` (the rust route's `library!()`) and
`project/route/macros` (the crates and pypi routes' `imports!()`). It does not cover a macro
that reads anything else, a build script writing a `.rs` for `include!`, or source kept or
committed. It holds because the reasons behind "never generate code" need a copy someone owns:
expansion leaves none, so nothing drifts, a fix reaches every program at its next build, and
the declaration is the knob. Its cost is errors that are harder to place: a macro's error is
a `compile_error!` naming the manifest or the import line it read, not yet the declaration's
file and line in the Cinch source, which is the next thing to give it.

Each macro's opening comment describes the generic fallback within the rule, should the
exception be withdrawn: a call by name for the rust and pypi routes, and for crates only a
fixed registry, since Rust has no reflection.

## The routes' status

| route | built | verified on cincha (2026-12-22) |
|---|---|---|
| `python` | `cinch-project --route python`: wheel with the shared library, manifest and loader | `import cinch_arrow; cinch_arrow.sum(path)` from a venv: `str`, `bytes` and `Path` arguments, `help()` shows the Cinch type, four threads at once agree; the wheel is unpacked with zipfile because the VM has no pip (apt's `python3-venv` is missing from infra/conf.py's packages), so `pip install` itself is not yet exercised |
| `rust` | a crate by path: root Cargo.toml, the driver's build script, crate root and macro | bench/embed-rust depends on it by path and calls `cinch_arrow::sum(path)`; static, linked into Rust's default PIE without `-z notext` |

Both libraries are free of text relocations. No Stage 3 patch was needed: the four gaps above
are worked around in the driver, so a `--route` option on the compiler stays a proposal.

## The crates and pypi routes

What a program writes, and what a build does, is in project/README.md, "Calling Rust and
Python". In brief:

```cinch
foreign import ccall "memchr::memmem::find" find: Held -> Held -> [IO] I64
foreign import ccall "py:pyarrow.compute.sum" pc-sum: Held -> [IO] Held
```

and `cinch-project --route all --crates routes/crates`. Nothing per call is written by a
person on the Rust side; on the Cinch side the declaration is the whole of it, with
`with-text` lending a string. Shown on cincha (patched Stage 3, `--opt 2`):
`routes/calls.cinch` calls memchr, regex, Rust's standard library, zlib, `os.path` and numpy,
and reads an Arrow file cinch-arrow wrote with arrow-rs's IPC reader (a builder and a reader
over a cursor, generic paths with their type arguments, values moved by `Given`) and with
pyarrow's;
`routes/default.cinch` the standard libraries with no manifest of its own; `compare.cinch`
arrow-rs (competitors' `arrow_rs_sum`) and pyarrow call by call. The README's "Speed" has the
cost against the shims: 2 ns a call, nothing measurable on a sum.

**Where "configure, never generate" was tested.** Calling a Rust function needs Rust tokens
that name it, compiled: Rust has no stable ABI and no reflection, and a generic function
exists only where it is instantiated. The route keeps every line of Rust a person writes or
owns fixed (`project/route/`: the traits, the two macros, `bridge.rs`), and produces the
per-import part when the build runs, from the program's declarations handed over as data:
a procedural macro reads them and expands to one instantiation of a fixed macro each,
inside rustc, as `#[derive]` does. No file of source is written, kept or owned, so nothing
can drift from its generator, and a fix to the route reaches every program at its next
build. The program's crates manifest is configuration (the crates, their pins). Expansion
inside the compiler is held as the exception below ("The macro"); a generator that wrote a
`.rs` shim per program would buy nothing more.
The Python half needs no instantiation at all in principle (a call by name is data); it
shares the Rust half's per-import symbol, since Stage 3 calls a foreign import by symbol.

**No Stage 3 change was needed.** Everything is in the driver, so nothing is behind a
`--route` compiler option yet, and nothing was added to the series' `stage3/`. What a `--route`
build of the compiler could do better, for when it is wanted:

1. **Emit the checked foreign import table as data** (symbol, ABI types, effects) beside a
   module's object, so the driver reads what the compiler checked instead of scanning
   source lines: a declaration over two lines, or a type alias, would then work.
2. **Admit `Bytes` and `String` at the boundary as a pointer and a length, kept alive for
   the call.** reference/15 already says `Bytes` is admitted; Stage 3 refuses it (friction
   27). The route lends text through a view (`with-text`: an allocation and a release around
   each call), which this would remove. It needs a seed half, so that our code stays
   accepted by both compilers.
3. **Let an opaque handle be null** (a `MaybeNull` opaque type), so a failed call could
   return null rather than an empty `Held` (friction 28).

Friction 24 (a foreign import is not a value) does not block the routes: `with-text` takes
a lambda that calls the import by name.

**Keyword arguments and the type reference.** A Python declaration names its keywords in
its symbol, `"py:pyarrow.compute.sum(min_count=)"`, the trailing parameters bound to them
in order, with `*` and `**` for a spread sequence and mapping (a `kwargs` dict built with
route/py), and `omit` leaving a keyword to Python's default; a Rust declaration may give its
parameters' Rust types the same way, `"...::digest(&[u8])"`, for a generic parameter. Both are
read by the existing macro from the program's own declaration, so they stay inside "The
macro" exception. Every type each route passes, how to build it from Cinch, and what is not
supported is in [route-types.md](route-types.md), each row backed by a test.

**What is left.** A Rust `Option<T>` parameter by value, an `Option<&T>` result of a
non-scalar, a callback, a struct by value and an iterator are not converted; an export cannot
return text or bytes; a `Held` cannot yet be released by Cinch's reference counting
(`Managed`), so a program releases each; the declarations are read one line each.

## Describing a package

`cinch-project describe pypi:NAME` or `crates:NAME[@VERSION]` writes the page for a package as
a Cinch program calls it: each public function and type, its documentation as its authors
wrote it, and the declaration for the `pypi` or `crates` route, a type the routes do not carry
yet marked in the line (project/README.md, "Describing a package"). Python's API comes from
importing the package on the VM (`inspect`, then `.pyi` stubs, then typeshed's); Rust's from
docs.rs's rustdoc JSON read through `rustdoc-types`, so no nightly compiler and no C. The page
is data rebuilt each run, never code. It is the first step of the Bindings aim on the fork's
`pehr/projects` branch (docs/cinch-bindings/beyond-c.md); the next is the routes reading a
declaration's types from the same description instead of the declaration repeating them.

## Order

1. Library mode lands (`cinch-project`), settling how the runtime starts when C owns `main`.
2. `rust` and `python` first: a Cinch library on crates.io or PyPI is what makes the language
   worth adopting. Both work from a path or a local wheel (above), and `--make-pypi` and
   `--make-cargo` lay a library out as a project each registry accepts, checked offline by
   `stage3.py package`; publishing itself is Pehr's decision, not done.
3. `crates` and `pypi` next, replacing the hand-written shims: working (above); the shims stay
   only as what the routes are timed against.
4. `describe` for both registries (above): a package named, its page of declarations.
   Working for semver and base64 from crates.io, semver from PyPI and `json`, checked on chatg
   by `stage3.py describe --check` (2026-12-23), which builds and calls declarations taken
   from the pages word for word: 11 through `crates`, 3 through `pypi`, all answers right.
