# Cinch across languages: the routes

Cinch advances as a language only if what it builds can be called conveniently from Python and
from Rust, and if it can itself call libraries from PyPI and from crates.io (Pehr, 2026-12-22).
Each of those is a **route**. Polishing them is real work, done as dedicated tasks.

| route | what it gives a user | today |
|---|---|---|
| `rust` | a Cinch library a Rust program depends on like a crate | `cinch-project --lib shared\|static`, linked through a build script (`competitors/build.rs`) |
| `python` | a Cinch library a Python program imports like a wheel | `cinch-project --lib shared`, loaded through `ctypes` with its signature typed by hand |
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

Compiler changes are kept as patches beside the others (`upstream/stage3/`, the ledger in
`upstream/README.md`) and sent upstream only when Pehr decides, item by item. Our half, the
driver, the shims and the packaging, lives here until a contributor or a second user makes a
repository of its own worth having.

## Library mode on Stage 3

`cinch-project --lib` (project/README.md, "Library mode") builds a library from Stage 3's
output without a compiler change: nothing in it is generated source, only data (the list of
exports) and a constructor kept as a source file of the driver. It works around four things
Stage 3 does, each of which a `--route` build could do instead:

1. **No library output.** Stage 3 compiles an export-only entry (no `main`) and emits each
   export as a plain C wrapper, but its CLI and the bootstrap crate's pass only link
   executables. The driver skips the pass's link and links the objects itself. Proposed:
   `cinch build --route rust|python` writes `lib<name>.so` and `.a` itself, by the steps
   below.
2. **Nothing starts the runtime without `main`.** The generated `main` calls
   `cinch_reclaim_enable` before any program code; an export-only program emits no `main`
   and nothing else calls it, though the runtime's own comment says "the code generator's
   global constructor calls it". The driver links a constructor that does. Proposed: when a
   program has exports and no `main`, emit the call in `@llvm.global_ctors`.
3. **Symbol names carry `@`** (`data/list.map@RO`), which an ELF linker reads as a symbol
   version, so no global Cinch symbol can be in a shared library's link. The driver merges
   everything and makes every symbol but the exports local first, which is what a Rust
   caller needs anyway. Proposed: under `--route`, give every definition that is not an
   export hidden visibility (or a name without `@`), so the plain link works and the
   merge step is only for keeping a static library's runtime private.
4. **Absolute pointers in `.text`.** Each closure entry carries
   `prefix <{ i64, i64 }> <{ tag, ptrtoint @tapp }>`, an absolute address inside code, so the
   library has text relocations whatever the PIC flags. Proposed: under `--route`, store
   the pointer as a 32-bit offset from the entry (`trunc (sub (ptrtoint @tapp), (ptrtoint
   @app))`, an `R_X86_64_PC32`), with the runtime's reader of the prefix adding it back; or
   keep the table in `.data.rel.ro`. Who reads that word has still to be traced.

None of these patches exists yet; each is a candidate for `upstream/stage3/`, behind the
route option, unsent. The Python route's next step is the typed signature a caller now
writes by hand (`argtypes`, `restype`): the library could carry its exports' signatures as
data the loader reads, which stays within "produce the artifact when it runs".

## The crates and pypi routes

What a program writes, and what a build does, is in project/README.md, "Routes". In brief:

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
build. The program's crates manifest is configuration (the crates, their pins). This is the
line drawn: if expansion inside the compiler counts as generating code, the narrowest
exception is exactly this one, a procedural macro over the declarations, with nothing
written to disk; a generator that wrote a `.rs` shim per program would buy nothing more.
The Python half needs no instantiation at all in principle (a call by name is data); it
shares the Rust half's per-import symbol, since Stage 3 calls a foreign import by symbol.

**No Stage 3 change was needed.** Everything is in the driver, so nothing is behind a
`--route` compiler option yet, and nothing was added to `upstream/stage3/`. What a `--route`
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

**What is left.** Python's default arguments and keyword arguments have no declared form
(a call passes positional arguments only); a Rust `Option<&T>` parameter, a callback, a
struct by value and an iterator are not converted; a `Held` cannot yet be released by
Cinch's reference counting (`Managed`), so a program releases each; the declarations are
read one line each.

## Order

1. Library mode lands (`cinch-project`), settling how the runtime starts when C owns `main`.
2. `rust` and `python` first: a Cinch library on crates.io or PyPI is what makes the language
   worth adopting.
3. `crates` and `pypi` next, replacing the hand-written shims: working (above); the shims stay
   only as what the routes are timed against, and for the `rust` bench.
