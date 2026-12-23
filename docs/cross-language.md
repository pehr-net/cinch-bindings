# Cinch across languages: the routes

Cinch advances as a language only if what it builds can be called conveniently from Python and
from Rust, and if it can itself call libraries from PyPI and from crates.io (Pehr, 2026-12-22).
Each of those is a **route**. Polishing them is real work, done as dedicated tasks.

| route | what it gives a user | today |
|---|---|---|
| `rust` | a Cinch library a Rust program depends on like a crate | a crate by path, `cinch_arrow::sum(path)`: one Cargo.toml naming the driver's build script and crate root; the exports bound from the manifest by a macro as the crate compiles (project/README.md, "Routes") |
| `python` | a Cinch library a Python program imports like a wheel | `cinch-project --route python` writes a wheel; `import cinch_arrow; cinch_arrow.sum(path)`, the signatures read from the manifest by a fixed loader |
| `crates` | a Cinch program calling a crate | by hand: an `extern "C"` shim crate, one wrapper per call (`competitors/`) |
| `pypi` | a Cinch program calling a PyPI package | by hand: CPython embedded in that shim through pyo3 |

The two comparisons that exist (`compare.cinch` here and in cinch-flatbuffers) are the first
users of `crates` and `pypi`, and the benches library mode adds are the first users of `rust`
and `python`. Every route keeps a bench that times Cinch against the library it competes with in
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
   global constructor calls it". The driver links a constructor that does. Proposed: when a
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
the same way. It is still code built from data, the thing "configure; never generate code"
guards against, so it is **Pehr's to rule on** before it is relied on:

- *The step*: binding named Rust functions to a library's exports.
- *The evidence*: Rust cannot name a function from data at run time. The alternatives are an
  `extern` block and wrapper written by hand per export (what the route replaces), or a build
  script writing a `.rs` into `OUT_DIR` for `include!`, a source file on disk nobody owns.
- *What it buys*: `cinch_arrow::sum(path)` with a safe signature and the Cinch type as its
  documentation, from the declaration alone.
- *The narrowest exception*: one fixed macro (`project/rust/exports`), expanding only the
  program's own export declarations, at compile time, never written out. If it is refused,
  the fallback within the rule is a generic call (`cinch_arrow::call("sum", ...)`), which
  is not what a Rust user calls convenient.

## The routes' status

| route | built | verified on cincha (2026-12-22) |
|---|---|---|
| `python` | `cinch-project --route python`: wheel with the shared library, manifest and loader | `import cinch_arrow; cinch_arrow.sum(path)` from a venv: `str`, `bytes` and `Path` arguments, `help()` shows the Cinch type, four threads at once agree; the wheel is unpacked with zipfile because the VM has no pip (apt's `python3-venv` is missing from infra/conf.py's packages), so `pip install` itself is not yet exercised |
| `rust` | a crate by path: root Cargo.toml, the driver's build script, crate root and macro | bench/embed-rust depends on it by path and calls `cinch_arrow::sum(path)`; static, linked into Rust's default PIE without `-z notext` |

Both libraries are free of text relocations. No Stage 3 patch was needed: the four gaps above
are worked around in the driver, so a `--route` option on the compiler stays a proposal.

## Order

1. Library mode lands (`cinch-project`), settling how the runtime starts when C owns `main`.
2. `rust` and `python` first: a Cinch library on crates.io or PyPI is what makes the language
   worth adopting. Both work from a path or a local wheel (above); publishing is not done.
3. `crates` and `pypi` next, replacing the hand-written shims.
