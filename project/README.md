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

## Calling Rust and Python

The `crates` and `pypi` routes run the other way: a Cinch program calls a Rust crate or a
Python package.

```bash
cinch-project ... --route crates|pypi|imports [--crates DIR] ENTRY
```

A program calls a Rust function from a crate, or a Python function from a package, by
declaring it and nothing else. The symbol of a foreign import is the Rust path, or `py:` and
the Python dotted name (`py:.name` is a method or attribute of the first argument):

```cinch
import route/held

foreign import ccall "memchr::memmem::find" find: Held -> Held -> [IO] I64
foreign import ccall "regex::Regex::new" regex-new: Held -> [IO] Held
foreign import ccall "py:pyarrow.compute.sum" pc-sum: Held -> [IO] Held
foreign import ccall "py:pyarrow.compute.sum(min_count=)" pc-sum-min: Held -> I64 -> [IO] Held
foreign import ccall "py:.as_py" as-py: Held -> [IO] I64

main: [IO] Int
main = do
  at <- with-text "hello, world" (\h -> with-text "world" (\n -> find h n))
  ...
```

`python3 infra/stage3.py routes --patched` builds and runs `routes/calls.cinch` (a call of
each kind, checked, then timed), `routes/default.cinch` and `routes/types.cinch` (every type
each way, keyword calls), the refused shapes of `routes/refused/`, and the export routes' type
test `routes/exports/`, on the VM. **[docs/route-types.md](../docs/route-types.md) lists every
type each route passes, in each direction, how to construct it from Cinch, and what is not
supported**, each row naming its test.

`--route` names the routes the build serves: `crates` (symbols with `::`), `pypi` (symbols
starting `py:`), `imports` for both, or `all` for these and the export routes above. `--crates DIR` names the program's crates manifest; without it the
build uses `route/default`, which holds no crate but the route itself, so a program still
reaches Rust's standard library and Python's (`routes/default.cinch`). With no `--route` the
build is the default, unchanged, and such an import fails at the link.

**What a declaration says.** The Cinch types are what crosses, and choose the conversion;
the Rust function's own parameter types come from the function, by inference. The symbol may
end in a parenthesised list. For Python it binds the trailing parameters, in order, to
keywords (`name=`), a sequence spread as positional arguments (`*`) or a mapping spread as
keywords (`**`, last): `"py:json.dumps(indent=, **)"`. For Rust it gives one Rust type per
parameter (`_` infers it), pinning a generic parameter inference cannot choose:
`"<sha2::Sha256 as sha2::Digest>::digest(&[u8])"`. Rust has no keyword arguments; an
optional Rust parameter is `Option<&T>`. Either kind of symbol may end in `~tag`, ignored but
for telling two declarations of one function apart (`"py:operator.getitem~i64"`). A Python
name no module holds is a builtin (`"py:int(base=)"`). docs/route-types.md has each type:

| declared | a Rust parameter receives | a Rust result | to Python | from Python |
|---|---|---|---|---|
| `I64`, `U8`, `F64`, ... (machine scalars) | that scalar or any integer it fits, checked; `I64` is a `u64` or `usize` parameter's bits | a scalar or `bool`; `None` and `Err` give the failure value (`I64`'s minimum, `failed-i64`) | `int`, `float` | `int` (`I64` taken modulo 2^64), `float`; `None` and an exception give the failure value |
| `Held` | lent: `&T` or `&mut T` of the value held, `&[u8]`, `&str` or `&Path` of text or bytes; `Option<&T>`, an empty `Held` as `None` | held: any value; `Err` and `None` give an empty `Held` | the object; a view of text as `str`, of bytes as `bytes`; an empty `Held` as `None`; `omit` leaves a keyword out | held, `None` included; an exception gives an empty `Held` |
| `Given` (`give h`) | the value held, moved out; text or bytes as `String`, `Vec<u8>` or `PathBuf` | as `Held` | as `Held` | as `Held` |
| `Unit` (result only) | | dropped; an `Err` is kept | | dropped |

`route/held` gives the rest: `with-text` and `with-bytes` lend Cinch text or bytes to a
callback as a `Held` view, released when it returns; `held-ok` says whether a call's `Held`
holds a value; `held-text` reads text back (a Rust string, bytes or path, a Python object's
`str()`) and `held-bytes` bytes (a Python `bytes`, `bytearray`, or `tobytes()`);
`held-none` is an empty `Held`, `None` to Python and to a Rust `Option`; `route-error` gives
the error the last failed call kept; `release` drops a `Held`, which the program does for
every one it gets. `route/py`, for the pypi route, builds Python's values from Cinch:
`py-bool`, `py-str`, `py-bytes`, `py-list-i64` and its kin, `py-tuple`, `kwargs` with
`kw-i64`, `kw-text` and the rest for a `**` dict, `omit` for a keyword left to its default,
and reads them back with `py-len`, `py-item-i64`, `py-key`, `py-is-none`. A `Held` is used on the thread that made it.
A generic Rust function names its type arguments in the path (`"f::<i64>"`); an `unsafe`
function is refused by rustc, so it is called through a safe function of a crate.

**What a build does.**

- **The declarations are read as data.** Every `foreign import ccall` line in the program's
  modules whose symbol is a route's, with its declared types (one line each; a type the
  table above does not hold is refused, naming the import).
- **The bridge is a crate built from configuration.** `DIR/Cargo.toml` lists the crates the
  program may call, locked in its `Cargo.lock` (`python3 infra/lock.py --crate DIR`), and
  roots its library at `route/bridge.rs`, the same file for every program, as a
  `staticlib`; cinch-arrow's is `routes/crates`. The build hands it the imports in
  `CINCH_ROUTE_IMPORTS`, and the route's macro crate (`route/macros`) turns each line into one
  instantiation of a fixed macro of `route/src/lib.rs` (`rust_import!`, `python_import!`):
  an `extern "C"` function under the declared symbol, its arguments and result converted by
  traits chosen by the declared types. Nothing is written as source; the instantiations
  exist only inside rustc, as a derive's do.
- **The bridge joins the program as one object.** Its static library is merged into one
  relocatable object (`ld.lld -r`, taking what the declared symbols need) and every symbol
  but those the program imports is made local (`llvm-objcopy --keep-global-symbols`), as
  `--lib` does with the runtime: the bridge's Rust standard library and allocator never
  meet the runtime's, and a symbol may hold `:` and `.`, which a shared library's export
  list cannot. The libraries the bridge needs natively (libpython for `pypi`) join the link.
- **Python is CPython, embedded** (pyo3), started at the first Python call; a name is
  resolved at its first call (the longest prefix that imports as a module, then attributes)
  and kept. Packages are those installed beside the interpreter: on the VMs, Debian's.
- **`route/held` joins the program's sources** from `route/cinch`, after the program's own
  root.

A build whose imports changed recompiles only the bridge crate itself, about 1 s on cincha;
its crates are built once per output directory. Each call through a route costs what its
conversions cost: 2 ns more than a hand-written
C-ABI shim on a call with no argument (`routes/calls.cinch`, the README's "Speed" has the
figures). A misuse found at run time (a `Held` of another type than the parameter, one
holding nothing, lent mutably twice in one call, an argument that does not fit) stops the
process with a message naming the import; nothing unwinds into Cinch.
