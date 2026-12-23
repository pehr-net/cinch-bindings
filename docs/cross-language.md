# Cinch across languages: the routes

Cinch advances as a language only if what it builds can be called conveniently from Python and
from Rust, and if it can itself call libraries from PyPI and from crates.io (Pehr, 2026-12-22).
Each of those is a **route**. Polishing them is real work, done as dedicated tasks.

| route | what it gives a user | today |
|---|---|---|
| `rust` | a Cinch library a Rust program depends on like a crate | `cinch-project --lib shared\|static`, linked through a build script (`competitors/build.rs`) |
| `python` | a Cinch library a Python program imports like a wheel | `cinch-project --lib shared`, loaded through `ctypes` with its signature typed by hand |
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

## Order

1. Library mode lands (`cinch-project`), settling how the runtime starts when C owns `main`.
2. `rust` and `python` first: a Cinch library on crates.io or PyPI is what makes the language
   worth adopting.
3. `crates` and `pypi` next, replacing the hand-written shims.
