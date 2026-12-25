# cinch-project

Builds a Cinch program of several modules with the self-hosted Stage 3 compiler, on the VM
only (`python3 infra/stage3.py program ENTRY`). Stage 3 compiles one module at a time; this
driver hands the program's modules to upstream's `cinch-bootstrap` crate, which joins them,
and links the result. `src/main.rs` opens with the full command line; this file says what a
build gives and what a caller keeps.

## Builds side by side

Builds into one `--out` at the same time do not meet. The first works in OUT itself, where it
reuses what the last build left (`OUT/pass`: an unchanged program is not compiled again). One that
starts while another works there gets a directory of its own under `OUT/.work`, says so in one
line, and reuses only the shared cache, so its entry, and the bridge of an import route, are built from nothing.

- **Finished files take their names by rename**: the program, the libraries with their manifest,
  the wheel. A reader sees a whole file, and the last build to finish has the name.
- **`--run` runs the copy this build made**, from a directory under `OUT/.work`, not `OUT/<stem>`.
- **`OUT/pass` is the last build's that worked in OUT itself.** `--keep` and `--compile-only` are
  asked for what is there, so they wait for that place, and say so. That promises only that this
  build worked in OUT itself: its lock ends with the driver, and the next build there replaces
  `pass`. **A step that reads `OUT/pass` after a build passes `--keep`, and lets nobody else build
  in OUT until it has read.**
- **A step that starts `OUT/<stem>` itself**, or loads the library, after the driver has ended
  needs an OUT of its own if another run may build the same name meanwhile.
- **What stays behind:** a build removes its directory when it or its program ends, also after a
  failure. A killed one leaves it, and the next build into OUT removes it, or says that it
  could not and goes on; a directory in use is locked and never taken. The empty lock files in
  `OUT/.work` stay.
- **Not protected: a build killed in OUT itself.** A compiler it had started may go on writing to
  `OUT/pass` while the next build works there. A queue that ends a whole job ends that compiler
  too, so this is about a driver killed by itself.
- **Not protected: `--make-pypi`, `--make-cargo` and `--make-prefix`.** They write straight into
  the directory they are given, with no lock and no rename, so two builds given the same one still
  meet. Give each its own.

## Scalar imports

`--scalar-imports` gives clang the standard library's arithmetic at each call site. Without it, a
primitive such as `wrapping-add-i64` is a call into the library object from every module of a
program, since Stage 3 compiles a module at a time. It is the step upstream's bootstrap makes for the
compiler's own build under `CINCH_SCALAR_IMPORTS=1`, needs no change to the compiler, and is off unless
asked for. At `--opt 0` it does nothing.

It takes only one-block functions on integers, with no memory access and at most one call of another such
function (`src/scalars.rs`). Library functions written in Cinch, such as `to-lower-ascii`, stay calls.

| What could go wrong | What rules it out |
| --- | --- |
| `library.ll` or `library.o` is another library's, left from an older build | the build is refused unless each has the hash the base's interfaces record; a unit test. `library.o` is checked in every build, with this option or without |
| Both are the recorded ones, and `library.o` was made from `library.ll` wrongly | nothing here: the two hashes show that one build wrote both, not that clang compiled the IR rightly |
| An object built with other scalars is taken from the cache | the bitcode's file is named by its digest, and the name is in the object's key |
| Two builds on one shared cache compile their scalars at once, perhaps with one process number each in its own sandbox | each compiles in its own place in OUT, and puts the finished file in the cache whole, under a lock; a unit test |
| A function does more than arithmetic | the rule takes a fixed list of instructions and refuses the rest; a unit test for each kind |
| A result is undefined for some operands, and inlining it changes the code around it | a function with `nsw`, `nuw`, `exact`, `disjoint`, `nneg`, `samesign` or a `range(..)` is refused; a unit test for each. A shift by the width or more has no such word, and the rule doesn't look for one: at `dd48b4847` and `434950609` each of the 23 variable shifts it takes is masked below its width first |
| A primitive's attributes differ from its caller's | the library's attributes are left behind, and a primitive with a `target-` attribute is not taken; clang gives each copy its caller's target |
| clang makes something wrong of code it could not see before | the port's own tests and conformance, run on the build that ships |
| Arithmetic on a secret, once inlined, becomes a branch or an address that depends on it | nothing here, and neither conformance nor a proof would show it. Leave the option off for cryptography until the machine code has been read again |

The option is outside every published claim: those are about the source and Stage 3's check of it. A port that
turns it on runs its whole conformance and its exports with it on, and its records say so. A published figure
names the option, and no table mixes builds with it and without it. Every program gets a note beside it,
`PROGRAM.build.json`, with its digest and how it was built, which a port's timing record reads. The two take their names in OUT together.

## Library mode

```bash
cinch-project ... --lib shared ENTRY   # OUT/lib<stem>.so
cinch-project ... --lib static ENTRY   # OUT/lib<stem>.a
cinch-project ... --route rust ENTRY   # the static library, for a crate (Routes, below)
cinch-project ... --route python ENTRY # the shared library, as OUT/wheels/<stem>-0.0.0-py3-none-linux_x86_64.whl
cinch-project ... --route all ENTRY    # both
cinch-project ... --make-pypi DIR --make-cargo DIR ENTRY   # packages for PyPI and crates.io (below)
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
  (`-O2`, a section per unit) but position-independent, and kept in `library-pic/` of the
  shared cache (`CINCH_SHARED_CACHE`), or of OUT without one, by the object's hash, clang's
  version and its arguments. Whoever can write that cache can replace the copy, as they can
  the compiler's own objects there, so a package for release is built without
  `CINCH_SHARED_CACHE` and makes its own. The shared link never says `-z notext`, so a text relocation
  would fail it.
- **A constructor tells the runtime the program counts references**
  (`src/library-init.ll`, an `llvm.global_ctors` entry calling `cinch_reclaim_enable`, made an
  object by llc: no C), the first thing a generated
  `main` does.

**The rule a caller keeps.** An export runs on the caller's thread and stack. Of what a
Cinch `main` sets up, a library gets the reference-counting switch, at load; the rest stays
with `main`:

- `process/args` is empty: there is no argv.
- There is no guarded program thread. A Cinch `main` runs on a thread with a large reserved
  stack, where overflowing it is exit 73; an export runs on the caller's stack, where deep
  recursion overflows it as a C function's would. A loop can be such recursion: a last call
  is a jump only when nothing is left to release after it, and a buffer, a builder or a `Nat`
  counter often is. Test an export with an input of many megabytes on a 2 MiB stack.
- Each calling thread gets its own heap on its first allocation, so exports may be called
  from several threads at once; what a call allocates is freed as in a program (200 calls
  of `cmp_cinch_arrow_sum` from Python: resident memory unchanged; four threads at once:
  the same sum).
- An export's effect row must be `Direct` (the compiler enforces it): nothing unwinds
  across the C boundary. A fault exits the process, as it would a Cinch program. Tasks
  spawned inside an export are untested.
- Running out of memory exits the process too: Python gets no exception and Rust no `Err`.
  A package whose input decides its memory says so, and gives its caller a limit to set.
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
it so a byte-string argument takes `bytes` or another buffer, and a `str` or a path where the
parameter is named for one (`text`, `name`, `path`); `help(cinch_arrow.sum)` shows the Cinch type. The wheel is packed by `python/wheel.py`, run by the driver with Python's own
zipfile; `wheel pack` replaces it on a host that carries the `wheel` package.

**rust**: a library's crate is one Cargo.toml, beside the program's entry and named for it:
cinch-arrow's (its `Cargo.toml`, beside `cinch-arrow.cinch`) is one. It names the driver's fixed build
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

## Publishing to PyPI and crates.io

The routes above serve a user who builds beside the Cinch tree. `--make-pypi` and
`--make-cargo` serve one who installs from PyPI or crates.io and has no Cinch compiler:
from the same entry, each lays the library out as a project its ecosystem accepts, with the
library prebuilt inside it. Either or both, in one build:

```bash
cinch-project --stage DIR --root . --out OUT --opt 2 \
  --make-pypi publish/pypi --make-cargo publish/cargo cinch-arrow.cinch
```

The entry is a library's (exports, no `main`), so the build writes no executable. Nothing in
either tree is written per library by hand: the metadata is configuration, every other file
is the driver's own, copied, and the trees are output, replaced whole by the next build (a
DIR holding a file the driver did not write is refused). Each file the driver writes carries
`DO NOT CHANGE` where its format takes a comment, naming what to edit instead.

**The metadata is the library's `package.toml`**, Cinch's own manifest (schema 2), at the
root: `version`, `description`, `license` (SPDX) and `license-file` are Cinch's fields, which
`cinch pkg licenses` reads too; a `[publish]` table, which Cinch's tools ignore, holds the
rest. The version is the repository's one number, and a release moves it there. The names on
PyPI and crates.io are the entry's stem, as the routes name them (`cinch-arrow`, imported as
`cinch_arrow`). cinch-arrow's own (its `package.toml`) shows every key:

| key | PyPI | crates.io |
|---|---|---|
| `version`, `description` | `version`, `description` | the same |
| `license` | `license`, with what every library links added (below) | the same |
| `license-file`, `[publish] notices` | `license-files`, with THIRD-PARTY-NOTICES.md | shipped in the crate (`include`) |
| `[publish] readme` | `readme` (README.md) | `readme` |
| `[publish] authors` | `authors` | `authors` |
| `[publish] repository`, `homepage`, `documentation` | `[project.urls]` | the same keys |
| `[publish] keywords` | `keywords` | `keywords`, the first five |
| `[publish] categories` | | `categories` (crates.io's slugs) |
| `[publish] classifiers` | `classifiers` (licence classifiers excepted) | |
| `[publish] requires-python` | `requires-python` (`>=3.9`, the loader's) | |

**What a package carries for other Cinch packages compiled in.** Their licence and notice files,
whole, at the end of THIRD-PARTY-NOTICES.md: `CINCH_PACKAGE_CREDITS` names a directory holding one
directory of such files per package (cinch-ports' kit fills it). The `license` expression is still
the library's own to state: a package under other terms adds them there.

**What every package carries besides its own code.** The library links Cinch's runtime and
standard library (Apache-2.0 WITH LLVM-exception), Rust's standard library and its
dependencies (offered under MIT OR Apache-2.0 and the like) and compiler-rt's builtins, so
the package's licence is the library's own `AND`
`Apache-2.0 WITH LLVM-exception AND Apache-2.0 AND MIT AND Unlicense`, and each package
carries `publish/THIRD-PARTY-NOTICES.md`, which names every component (read from the runtime
archive's members), the licence chosen where one offers several, and their texts. A library
that calls crates or Python through a route links the bridge's crates too, whose licences
nothing gathers yet, so `--make-*` refuses one.

**`--make-pypi DIR`** writes a PyPI project and builds it:

```
DIR/pyproject.toml              [project] metadata, setuptools as the build backend
DIR/setup.py                    publish/setup.py: the wheel is platlib, tagged py3-none
DIR/README.md, LICENSE, NOTICE, THIRD-PARTY-NOTICES.md
DIR/src/cinch_arrow/__init__.py the loader, python/cinch_library.py
DIR/src/cinch_arrow/libcinch_arrow.so, exports.json
DIR/dist/cinch_arrow-0.1.0-py3-none-<platform>.whl
```

The wheel is built from that tree by setuptools' own PEP 517 backend (the distro's
`python3-setuptools`), so `pip wheel DIR` makes the same one. It is tagged `py3-none`, since
ctypes, not Python's ABI, calls the library, and it is platlib (`Root-Is-Purelib: false`),
since the library is built for one platform: the fixed publish/setup.py says both, as
setuptools would otherwise build a pure wheel, which auditwheel refuses. PyPI accepts a Linux
wheel only under a manylinux or musllinux tag, which says which glibc it needs; `auditwheel repair` establishes
it from the library's symbol versions and retags the wheel in DIR/dist, and
`twine check --strict` checks the result. Both run when the host carries them (apt's
`python3-auditwheel` with `patchelf`, and `twine`); without them the wheel keeps its
`linux_<arch>` tag, which PyPI refuses, and the build says so. The tag follows the glibc the
build host links against: cinch-arrow's library, built on Ubuntu 26.04 (glibc 2.43), asks for
symbols up to `GLIBC_2.39`, so auditwheel can give it no wider tag than
`manylinux_2_39_x86_64`, which installs on distributions of 2024 and later; a wider reach
means building on an older glibc. The tag asked for is auditwheel's own setting,
`AUDITWHEEL_PLAT` (`manylinux_2_28_x86_64`, as PyPA's manylinux images set it); unset,
auditwheel gives the widest the library allows, and a library that needs more than the tag
asked for is refused. No sdist is made: an sdist of
a prebuilt library would carry the same binary and build it into a wheel for any platform,
wrongly, so the project publishes wheels only, as binary-only projects do; the source is the
Cinch tree the repository holds.

The loader gives each function its signature at run time (`help()`, `inspect.signature`, an
interactive shell's completion), but not to a static checker or an editor's completion,
which read a `.pyi` stub; a stub is source per library, and whether to write one is to be
decided.

**Every shared library a package carries** is stripped of what no caller's load reads (debug
information, the static symbol table, the bitcode Rust's standard library embeds) and has the
SONAME `lib<name>.so.<abi>`, `abi` being package.toml's version's first number, or its first two below 1.0, set by
patchelf so the version is read in one place. **File dates** in the wheel and the crate follow
`SOURCE_DATE_EPOCH`, which the caller sets to the port commit's time (`stage3.py package`
does); unset, the build says its result is not reproducible.

**`--make-cargo DIR`** writes a cargo workspace of two crates:

```
DIR/Cargo.toml                               the workspace: the two crates below
DIR/cinch-arrow/Cargo.toml                   [package] metadata, `links`, `include`
DIR/cinch-arrow/build.rs, src/lib.rs         rust/build.rs and rust/lib.rs
DIR/cinch-arrow/prebuilt/x86_64-unknown-linux-gnu/libcinch_arrow.a, .exports.json
DIR/cinch-arrow/README.md, LICENSE, NOTICE, THIRD-PARTY-NOTICES.md
DIR/cinch-exports/Cargo.toml, src/lib.rs, LICENSE, NOTICE   the macro, rust/exports
```

The library's crate carries the static library for its target, so its user needs neither the
driver nor a compiler: the fixed build script (`rust/build.rs`) links `prebuilt/<target>/`
when the crate holds one, and refuses another target by name. The crate root calls the
same macro as the rust route, which reads the manifest beside the library; a procedural
macro is a crate of its own, so the macro is the second crate, which the first depends on by
version and path, as crates.io and `cargo package --workspace` both accept. crates.io
refuses a `.crate` over 10 MiB, and a static library holds the whole runtime and standard
library object, so the crate carries what the exports reach and nothing more: GNU ld's
`-r --gc-sections`, rooted at the exports, drops every section they do not reach (lld refuses
`--gc-sections` with `-r`; a constructor's `.init_array` is kept), and `llvm-objcopy` strips
debug information, the bitcode Rust's standard library embeds (`.llvmbc`) and the local
symbols no relocation names.
For cinch-arrow (2026-12-23, cincha): the static library is 81.2 MB as linked and 2.8 MB as
packed; the `.crate` is 514 KB, the macro's 8 KB; the wheel is 1.5 MB, the shared library
inside it 5.3 MB.

**`--make-prefix DIR`** lays both libraries out as an install prefix, the tree a
distribution's package installs (cinch-bindings' docs/packaging.md):

```
DIR/lib/lib<name>.so.<abi>, lib<name>.so -> it    the shared library, stripped, with its SONAME
DIR/lib/lib<name>.a                                 the static library, cut as the crate's is
DIR/lib/lib<name>.exports.json                      the exports manifest
DIR/lib/pkgconfig/<stem>.pc                         relocatable, through ${pcfiledir}
DIR/share/doc/<stem>/                               README.md, LICENSE, NOTICE, THIRD-PARTY-NOTICES.md
```

A crate links that library instead of building or unpacking one when `CINCH_SYSTEM_LIBRARY`
is `1`, or when it carries nothing prebuilt and `CINCH_PROJECT` is unset, as a distribution's
source package of the crate does: its build script asks pkg-config (`PKG_CONFIG_PATH`) for the
library's directory and finds the manifest there (rust/build.rs). The Nix function
`cinchPort` (nix/cinch-port.nix, the repository's flake) builds this prefix from a port's
source.

**Checked** by `python3 infra/stage3.py package --patched`, on the VM, offline: the wheel pip
installed into a fresh venv from DIR/dist (`--no-index`) and `cinch_arrow.sum` called on a
file whose sum is known; `cargo package --workspace` over the cargo tree; and
`bench/publish-consumer`, a crate that depends on
`cinch-arrow = "0.1.0"` and nothing else, built against the unpacked `.crate` files through
`[patch.crates-io]` with no Cinch compiler in its environment, and run on the same file.
That build is the verification `cargo package` would make itself, and more (it links and
runs): cargo 1.100.1 verifies a crate whose dependency is another crate of the workspace
through a temporary registry, which offline fails inside cargo ("no hash listed for
cinch-exports"), so the step packs with `--no-verify`.

The same run lays the packages out twice from one build and requires the same bytes, reads
the SONAME, checks the macro crate's NOTICE, and, where the host has pkg-config, builds the
consumer again with `CINCH_SYSTEM_LIBRARY=1` against the prefix.

**What is still missing.** A wheel and a static library for each further platform (one
build per target, as the `prebuilt/<target>/` layout and the wheel tags expect: aarch64,
musl); type stubs, which are to be decided; the licences of a route bridge's crates. None of this
has been published, and nothing here publishes.

**Publishing, step by step**, each package to be decided on its own:

1. Choose the names: `cinch-arrow` on PyPI and crates.io, and `cinch-exports`, the macro's
   crate, which every Cinch library's crate depends on and which is published once, before
   the first library. Check each is free.
2. Set the version in `package.toml` (and `cinch-exports`' in `rust/exports/Cargo.toml`
   when the macro changes), and run `python3 infra/stage3.py package --patched` on a host
   with auditwheel and twine; its trees are in `target/publish-up-<lane>/` on the VM.
3. PyPI: from a machine with the API token, `twine upload DIR/dist/*.whl` (the manylinux
   wheel only), or TestPyPI first with `--repository testpypi`.
4. crates.io: from a machine with the token, `cargo publish -p cinch-exports` first, then
   `cargo publish -p cinch-arrow`, both in DIR (or `cargo publish --workspace`, which orders
   them).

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
  `staticlib`; this repository's route checks use `routes/crates`. The build hands it the imports in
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
- **The route's modules join the program's sources** from `route/cinch`, after the program's
  own root: `route/held` for an import route, `route/lent` for a library's exports.
- **The driver's route sources must be the run's.** The driver reads `route/` from where it
  was built, while a crates manifest under the root reaches `project/route/bridge.rs` there.
  So when the root holds a `project/route/` that is not the driver's own, the two must hold
  the same files byte for byte (a `target/` directory aside); otherwise the build is
  refused, naming both directories and the first file that differs, and the fix is to
  rebuild cinch-project from the run's `project/`.
- **`project/` builds shipped alone.** Its `LICENSE` is a copy of the repository's, which the
  driver carries into the packages it lays out; a unit test holds the two equal where both
  are present, so a change to one is copied to the other.

A build whose imports changed recompiles only the bridge crate itself, about 1 s on cincha;
its crates are built once per output directory. Each call through a route costs what its
conversions cost: 2 ns more than a hand-written
C-ABI shim on a call with no argument (`routes/calls.cinch`, the README's "Speed" has the
figures). A misuse found at run time (a `Held` of another type than the parameter, one
holding nothing, lent mutably twice in one call, an argument that does not fit) stops the
process with a message naming the import; nothing unwinds into Cinch.

## Describing a package

```bash
cinch-project describe pypi:NAME[@VERSION] [--from DIR] [--out DIR]
cinch-project describe crates:NAME[@VERSION] --from FILE [--out DIR]
python3 infra/stage3.py describe pypi:semver crates:base64 ...   # on the VM, pages into scratch/describe/
python3 infra/stage3.py describe --check   # the sample pages, and declarations taken from them built and called
```

A package named, its page written: every public function and type, its documentation as its
authors wrote it, and the Cinch declaration that calls it through the `pypi` or `crates` route
above. A parameter or result whose type the routes do not carry yet is marked in the line,
`<not carried: &mut [u8]>`, with the reason and the nearest way beside it (from
[docs/route-types.md](../docs/route-types.md)). Each page is `OUT/<registry>-<name>-<version>.md`,
with the same description as data beside it (`.json`); both are rebuilt by each run and never
kept as code, so a declaration stays the program's to write and the page only shows how
(the rule "configure; never generate code"). docs/cinch-bindings/beyond-c.md on the fork's
`pehr/projects` branch is the aim this is the first step of.

`describe` is `cinch-describe` (`describe/`), a crate of its own because it needs no Cinch
compiler; the driver runs it, from `CINCH_DESCRIBE`, beside itself, or on PATH. No C anywhere:

- **Python**: the package imported by `describe/python/describe.py` in a Python of its own
  (`CINCH_PYTHON`, `python3 -I`). A signature is `inspect.signature`'s (which reads a compiled
  function's `__text_signature__`), else the package's own `.pyi` stubs, else typeshed's
  `types-NAME` stubs beside it; annotations travel as text, parsed by the crate. Public is
  `__all__`, else what the package itself defines without a leading `_`. A class gives its
  constructor (`py:mod.Class`), class and static methods, methods and properties
  (`py:.name`, the object first); an optional parameter is bound as a keyword (`name=`), so a
  program leaves it with `omit`. Importing runs the package's code, so it happens on the VM.
- **Rust**: docs.rs's rustdoc JSON for the crate (`--from`, zstd or plain), read through
  `rustdoc-types` at the format it carries: 0.61 reads format 61, and another format is
  refused naming the pin to move. Every public item reachable from the crate root, at the
  path a user names it by (a re-export at its re-exported path); a type's inherent methods
  and its trait impls (`<T as Trait>::f`, a `Display` type's text through `ToString`); a
  trait's methods, shown for the implementor the crate's own constants hold. A generic the
  route cannot infer is pinned in the symbol's type list: `AsRef<[u8]>` to `&[u8]`, a bound
  by one of the crate's traits to its implementor.

**What reaches the VM, and how.** `stage3.py describe` ships the tree, then in the fetch
sandbox fetches the crates this crate builds from and what each SPEC is read from
(`describe/python/fetch.py`): docs.rs's JSON; nothing for Python's standard library or a
package the host has installed (apt, our builds' rule); else the release's wheel from PyPI,
its sha256 checked, unpacked by zipfile and never installed or run (a pure wheel before one for
the VM's CPython; never an sdist, whose build runs its code), with `types-NAME` beside it when
PyPI has it. Then, in the build sandbox, offline: the crate's tests, the pages, and the
driver's `describe` checked to give the same page as `cinch-describe` itself (when the VM
holds the patched Stage 3 tree it is built against). The pages come back to the
workstation's `scratch/describe/` and are removed from the VM.

**What it writes.** The pages are the product, a few hundred kilobytes for a package the size
of base64 (2026-12-23: semver's crate 38 calls, 37 with every type carried; base64's 62 and 55;
semver on PyPI 42 and 42; `json` 11 and 11). Every type carried means the declaration follows
the routes' type rules; describe compiles none of them. The fetched files are a cache, in the VM's
`src/describe/`, each replaced by the next fetch of the same name and version: a few tens of
kilobytes of JSON a crate, a wheel's unpacked size a Python package. The crate's build is a
cache in `target/describe-target`.

**What is checked to call as declared.** `describe --check` writes the four sample pages, then
builds `routes/describe/crates.cinch` and `pypi.cinch` against the patched Stage 3 tree and runs
them. Every `foreign import` under a `-- scratch/describe/PAGE` comment in those programs must be
a line of that page word for word, or the check stops before building; each program then calls
its imports and compares the answer. 2026-12-23 on chatg: crates, 11 declarations (semver's
`Version::parse`, `to_string`, `VersionReq::parse` and `matches`; base64's `Alphabet::new`,
`GeneralPurposeConfig::new`, `GeneralPurpose::new`, the engine's `encode` and `decode`, the free
`encode` and `decode`), 8 checks; pypi, 3 declarations (semver's `Version.parse` with
`optional_minor_and_patch=`, `compare`, and `json.dumps` with every keyword, `sort_keys` given
and `indent` omitted), 6 checks; all passed. base64's `STANDARD` is a constant no route reads, so
the check makes the same engine from its alphabet and config.

The check needs the lane's own patched Stage 3 tree on the VM (`work/cinch-stage3-up-LANE`, a
lane being the checkout's name, so a `pul workspace` checkout has one of its own): without it the
build step stops with `no matching package named cinch-bootstrap`. Build it first with
`python3 infra/stage3.py build --patched --stack girdwood`, about eight minutes on chatg.

**What the samples show the routes lack**, in the order the pages meet it: a constant or
static (base64's `STANDARD` engine, the crate's usual way in) is not a call, so no route
reaches one; a `&mut [u8]` output buffer; a generic bounded by an iterator; a callback; an
`Option<&dyn Error>` result. Python's packages need nothing the pypi route lacks, but almost
every parameter crosses as `Held` because few are annotated. Whether each declaration builds
and runs is not yet checked by compiling it; that is the next step's test (docs/cinch-bindings,
"Types driven by the description").
