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
```

The entry declares `foreign export ccall "symbol" name: Type` for each function a caller
gets, and has no `main`: the caller supplies it (Cinch's CONFORMANCE.md, D65). The stem's
hyphens become underscores, so `cinch-arrow.cinch` gives `libcinch_arrow.so`.
`cinch-arrow.cinch` is the example, called from Rust (`competitors/src/bin/embed.rs`) and
from Python (`bench/embed-python.py`, ctypes).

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
- **A shared library has text relocations** (`-z notext`, `DT_TEXTREL`). Stage 3 puts an
  absolute pointer in the prefix data of each closure entry, inside `.text`, which no PIC
  flag makes relative. The loader patches those pages at load time, so they are not shared
  between processes, and a system that forbids text relocations (SELinux `execmod`) refuses
  the library. A static library's caller links with `-Wl,-z,notext` when it builds a
  position-independent executable, as Rust does by default (`competitors/build.rs`).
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

```bash
cinch-project ... --route crates|pypi|all [--crates DIR] ENTRY
```

A program calls a Rust function from a crate, or a Python function from a package, by
declaring it and nothing else. The symbol of a foreign import is the Rust path, or `py:` and
the Python dotted name (`py:.name` is a method or attribute of the first argument):

```cinch
import route/held

foreign import ccall "memchr::memmem::find" find: Held -> Held -> [IO] I64
foreign import ccall "regex::Regex::new" regex-new: Held -> [IO] Held
foreign import ccall "py:pyarrow.compute.sum" pc-sum: Held -> [IO] Held
foreign import ccall "py:.as_py" as-py: Held -> [IO] I64

main: [IO] Int
main = do
  at <- with-text "hello, world" (\h -> with-text "world" (\n -> find h n))
  ...
```

`python3 infra/stage3.py routes --patched` builds and runs `routes/calls.cinch` (a call of
each kind, checked, then timed) and `routes/default.cinch` on the VM.

`--route` names the routes the build serves: `crates` (symbols with `::`), `pypi` (symbols
starting `py:`), or `all`. `--crates DIR` names the program's crates manifest; without it the
build uses `route/default`, which holds no crate but the route itself, so a program still
reaches Rust's standard library and Python's (`routes/default.cinch`). With no `--route` the
build is the default, unchanged, and such an import fails at the link.

**What a declaration says.** The Cinch types are what crosses, and choose the conversion;
the Rust function's own parameter types come from the function, by inference:

| declared | a Rust parameter receives | a Rust result | to Python | from Python |
|---|---|---|---|---|
| `I64`, `U8`, `F64`, ... (machine scalars) | that scalar or any integer it fits, checked; `I64` is a `u64` or `usize` parameter's bits | a scalar or `bool`; `None` and `Err` give the failure value (`I64`'s minimum, `failed-i64`) | `int`, `float` | `int` (`I64` taken modulo 2^64), `float`; `None` and an exception give the failure value |
| `Held` | lent: `&T` or `&mut T` of the value held, `&[u8]`, `&str` or `&Path` of text or bytes | held: any value; `Err` and `None` give an empty `Held` | the object; a view of text as `str`, of bytes as `bytes`; an empty `Held` as `None` | held, `None` included; an exception gives an empty `Held` |
| `Given` (`give h`) | the value held, moved out; text or bytes as `String`, `Vec<u8>` or `PathBuf` | as `Held` | as `Held` | as `Held` |
| `Unit` (result only) | | dropped; an `Err` is kept | | dropped |

`route/held` gives the rest: `with-text` and `with-bytes` lend Cinch text or bytes to a
callback as a `Held` view, released when it returns; `held-ok` says whether a call's `Held`
holds a value; `held-text` reads text back (a Rust string or bytes, a Python object's
`str()`); `route-error` gives the error the last failed call kept; `release` drops a `Held`,
which the program does for every one it gets. A `Held` is used on the thread that made it.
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
