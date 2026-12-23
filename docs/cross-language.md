# Cinch across languages: the routes

Cinch advances as a language only if what it builds can be called conveniently from Python and
from Rust, and if it can itself call libraries from PyPI and from crates.io (Pehr, 2026-12-22).
Each of those is a **route**. Polishing them is real work, done as dedicated tasks.

| route | what it gives a user | today |
|---|---|---|
| `rust` | a Cinch library a Rust program depends on like a crate | library mode in `cinch-project`, in progress |
| `python` | a Cinch library a Python program imports like a wheel | library mode, loaded through `ctypes`, in progress |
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

## Order

1. Library mode lands (`cinch-project`), settling how the runtime starts when C owns `main`.
2. `rust` and `python` first: a Cinch library on crates.io or PyPI is what makes the language
   worth adopting.
3. `crates` and `pypi` next, replacing the hand-written shims.
