# cinch-project

Builds a Cinch program of several modules with the self-hosted Stage 3 compiler, on the VM
only (`python3 infra/stage3.py program ENTRY`). Stage 3 compiles one module at a time; this
driver hands the program's modules to upstream's `cinch-bootstrap` crate, which joins them,
and links the result. `src/main.rs` opens with the full command line; this file says what a
build gives and what a caller keeps.

## Library mode

```bash
cinch-project ... --lib shared ENTRY   # OUT/lib<stem>.so
cinch-project ... --lib static ENTRY   # OUT/lib<stem>.a
cinch-project ... --route rust ENTRY   # the static library, for a crate (Routes, below)
cinch-project ... --route python ENTRY # the shared library, as OUT/wheels/<stem>-0.0.0-py3-none-linux_x86_64.whl
cinch-project ... --route all ENTRY    # both
```

The entry declares `foreign export ccall "symbol" name: Type` for each function a caller
gets, and has no `main`: the caller supplies it (Cinch's CONFORMANCE.md, D65). The stem's
hyphens become underscores, so `cinch-arrow.cinch` gives `libcinch_arrow.so`.
`cinch-arrow.cinch` is the example, called from Rust (`bench/embed-rust`, through its
crate) and from Python (`bench/embed-python.py`, through its wheel). Beside every library
goes `OUT/lib<stem>.exports.json`, its exports as data (Routes, below).

What the build does:

- **Every module is compiled position-independent** (`-fPIC`, and ThinLTO told
  `-relocation-model=pic`, since bitcode compiled from IR carries no PIC level).
- **The library's only global symbols are its exports.** The objects, the standard library
  object and the runtime archive are merged into one relocatable object (`ld.lld -r`, which
  also runs ThinLTO at `--opt 2`), and every symbol but the exports is made local
  (`llvm-objcopy --keep-global-symbols`). The runtime is a Rust static library, so this is
  what lets a Rust program link the library, static or shared, beside its own std and
  allocator. It is also what lets a shared library link at all: Stage 3's symbol names
  carry `@` (`data/list.map@RO`), which an ELF linker reads as a symbol version.
- **The library has no text relocations**, so it loads where they are forbidden (SELinux
  `execmod`) and its code pages are shared between processes, and a static one links into a
  position-independent executable, as Rust builds by default, without `-z notext`. The
  standard library object Stage 3 links was compiled by the pinned library-provider seed,
  whose apply stubs carry, as prefix data in code, a magic word and the absolute address of
  each stub's tail-call twin (`stub_def` in the seed's codegen); a caller of an unknown
  function reads them to enter the twin. A library links a copy compiled from that object's
  own IR (`library.ll`, beside it) with both words zero, so every caller takes the ordinary
  call, which is what the seed's codegen does itself for a `--shared` build. The copy is
  compiled once per provider object (3.5 minutes on cincha), as the seed assembles it
  (`-O2`, a section per unit) but position-independent, and kept in `OUT/base` by the
  object's hash. The shared link never says `-z notext`, so a text relocation would fail it.
- **A constructor tells the runtime the program counts references**
  (`src/library-init.c`, calling `cinch_reclaim_enable`), the first thing a generated
  `main` does.

**The rule a caller keeps.** An export runs on the caller's thread and stack. Of what a
Cinch `main` sets up, a library gets the reference-counting switch, at load; the rest stays
with `main`:

- `process-args` is empty: there is no argv.
- There is no guarded program thread. A Cinch `main` runs on a thread with a large reserved
  stack, where overflowing it is exit 73; an export runs on the caller's stack, where deep
  recursion overflows it as a C function's would. cinch-arrow's reader recurses only as
  deep as a type's nesting (64 at most).
- Each calling thread gets its own heap on its first allocation, so exports may be called
  from several threads at once; what a call allocates is freed as in a program (200 calls
  of `cmp_cinch_arrow_sum` from Python: resident memory unchanged; four threads at once:
  the same sum).
- An export's effect row must be `Direct` (the compiler enforces it): nothing unwinds
  across the C boundary. A fault exits the process, as it would a Cinch program. Tasks
  spawned inside an export are untested.
- Memory a caller lends (a path's bytes) is read during the call only; an export that keeps
  it copies it, as `cinch-arrow.cinch` does.
- `--link` arguments go to a shared library's link; a static library's caller links what
  the library needs (`-ldl -lpthread -lm`, which a Rust or C program has anyway).

A static library holds the whole standard library object and runtime, unstripped (81 MB
for cinch-arrow); the caller's link keeps what is used. The shared one is 5 MB.

What the compiler could do instead is in docs/cross-language.md, "Library mode on Stage 3".

## Routes

A route makes a library callable from a language as that language's own kind of package,
from the program's `foreign export` declarations alone: nothing is written per library,
neither by a person nor by a generator. The driver writes the exports as data, and each
route's loader is one fixed file, the same for every library, that reads them when it runs.

**The manifest**, `OUT/lib<stem>.exports.json` (`src/exports.rs`), lists each export: its C
symbol, the Cinch name and type as declared, each C parameter and the result with the C type
its Cinch type lowers to (as Stage 3's `foreign.cinch` lowers it), and the arguments a caller
passes. A declaration is read as one line, `foreign export ccall "symbol" name: Type`, and the
parameter names from the first equation of `name`. Two conventions make an argument out of
parameters:

- **The name** is the Cinch function's, hyphens as underscores: `sum` gives `cinch_arrow.sum`
  and `cinch_arrow::sum`. The C symbol stays the C caller's; Stage 3 reserves `cinch_` for
  its runtime, so a library's symbols cannot carry its own name when that starts `cinch`.
- **A byte string is a `RawPtr U8` followed by an integer**, its length: the C idiom of a
  pointer and a length, one argument to a caller (`bytes` in the manifest). An export takes a
  path or any text this way; `cinch-arrow.cinch`'s `sum` copies the bytes before it reads.

Every other parameter is its C type: the fixed-width integers and floats, and a bare pointer.
An export whose parameter or result is an aggregate or an opaque handle has no C type in the
manifest; Rust leaves it out and Python refuses it when called, naming it.

**python**: `--route python` packs the shared library, the manifest and the loader
(`python/cinch_library.py`, as the package's `__init__.py`) as a wheel tagged
`py3-none-linux_<arch>`, since ctypes, not Python's ABI, calls it (`--package-version`,
0.0.0 unless given). A Python user installs and calls it:

```bash
python3 -m venv --system-site-packages venv
venv/bin/pip install --no-index --find-links OUT/wheels cinch-arrow
```
```python
import cinch_arrow
cinch_arrow.sum("table.arrow")
```

The loader binds each export with ctypes from the manifest (`argtypes`, `restype`) and wraps
it so a byte-string argument takes `bytes`, `str` or a path; `help(cinch_arrow.sum)` shows
the Cinch type. The wheel is packed by `python/wheel.py`, run by the driver with Python's own
zipfile; `wheel pack` replaces it on a host that carries the `wheel` package.

**rust**: a library's crate is one Cargo.toml, beside the program's entry and named for it:
this repository's own (`../Cargo.toml`) is cinch-arrow's. It names the driver's fixed build
script and crate root (`rust/build.rs`, `rust/lib.rs`) and depends on the macro that binds
the exports (`rust/exports`, a procedural macro):

```toml
[package]
name = "cinch-arrow"            # builds cinch-arrow.cinch, beside this file
build = "project/rust/build.rs"
links = "cinch_arrow"
[lib]
path = "project/rust/lib.rs"
[dependencies]
cinch-exports = { path = "project/rust/exports" }
```

A Rust user depends on it by path and calls it:

```toml
cinch-arrow = { path = "../cinch-arrow" }
```
```rust
let total: i64 = cinch_arrow::sum(path);
```

The build script runs `cinch-project --route rust` into `OUT_DIR`, links the static library
and hands the manifest to the macro (`CINCH_EXPORTS`); `CINCH_PROJECT` and `CINCH_STAGE`
name the driver and the Stage 3 directory, and `CINCH_OPT` the level (2). The macro reads the
manifest each time the crate compiles and gives one `pub fn` per export, with the declared
Cinch type as its documentation; a byte-string argument takes `impl AsRef<[u8]>` (a `&str`,
`String` or slice). Such a function is safe: an export reads what a call lends during the call
only and cannot unwind. One with a bare pointer argument is an `unsafe fn`. The functions
exist only inside the compiler: no source file is written, kept or committed.

`bench/embed-rust` and `bench/embed-python.py` are each route's first user, and
`python3 infra/stage3.py embed --patched` builds and runs both on the VM.

