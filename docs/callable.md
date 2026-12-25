# Making a Cinch library callable from Rust and Python

You have a library written in Cinch, and want a Rust program to add it with `cargo add` and a
Python program with `pip install`, neither needing a Cinch compiler. You write three things:

- a. **an exports module**, one Cinch file naming the functions a caller gets;
- b. **cases**, inputs with the answer each must give, run from both languages;
- c. **`package.toml`**, the name, version, licence and description the packages carry.

You write no Rust, no Python and no build script. `cinch-project` compiles the library and lays
out a wheel and a crate; one fixed loader for each language reads the list of exports and makes
ordinary functions of them. [project/README.md](../project/README.md) is the reference for all
of that. This page is the order to do things in, with an example of each kind of function, and
[callable-lessons.md](callable-lessons.md) lists what went wrong for others.

The examples are taken from libraries made callable this way, shortened where `...` says so. The
forms marked *untested* have not yet passed their cases from either language. The others have, on
plain Cinch, from both, with nothing leaked: cinch-compression's 14 functions, in 94 cases.

## 1. Choose the functions

- a. Export what a caller of that language is missing. A compression library exports
  "decompress these bytes"; an Arrow reader exports "are these bytes safe to open?", because the
  caller already has a library that reads the columns.
- b. Bytes, integers and yes or no cross the boundary well. A table, a tree or a list does not:
  export the bytes that stand for it, in a format the caller's own libraries read.
- c. Every argument must be something a Rust or Python program already has. cinch-flatbuffers
  checks a buffer against a schema, which in Cinch is a value; its export takes the `.bfbs` file
  that FlatBuffers' own compiler writes, and checks that too, since it also comes from outside.
- d. Make each call whole: all the input in, all the answer out. There is no streaming, and
  nothing is kept between calls. A key or a schema given each time is copied and read each time,
  so say so on the package's page if that is slow.

## 2. Write the exports module

It is one file at the library's root, and its name names the packages: `cinch-compression.cinch`
becomes `cinch-compression` on PyPI and crates.io, imported as `cinch_compression`. It has no
`main`. Each function a caller gets is a thin wrapper over your own, with a declaration on one
line:

```cinch
foreign export ccall "cc_gzip_decompress" gzip-decompress: RawPtr U8 -> I64 -> I64 -> RawPtr U8 -> I64 -> [IO] I64
```

- a. **The Cinch name is what callers see**, hyphens turned to underscores: `gzip_decompress`.
- b. **The quoted symbol is for the linker.** Start it with a few letters of your own; Stage 3,
  the Cinch compiler these packages are built with, reserves `cinch_`.
- c. **A `RawPtr U8` and the integer after it are one byte string**, a pointer and its length.
  The caller passes `bytes`, or `&[u8]`, and never sees the length.
- d. **`out` and `cap` are a buffer the loader lends for the answer.** They are recognised by
  those two names, and the caller never sees them.
- e. **Parameter names are read from the function's first equation**, so write plain names there,
  with `out` and `cap` last. If they go unrecognised, callers see two more arguments.
- f. **If your own function already has the public name**, import it under another:
  `import lz4/compress (lz4-block-compress as block-packed)`.

The module `route/lent`, which `cinch-project` supplies, is the only unsafe code involved:
`lent-bytes` copies a caller's bytes in, and `lent-out` writes the answer.

### Bytes in, a number out (*untested*)

From cinch-arrow, whether bytes from elsewhere are a sound Arrow file:

```cinch
check: RawPtr U8 -> I64 -> I64
check input len = case ipc-read (lent-bytes input len) of
  Ok _ -> 0
  Err e -> code e

foreign export ccall "ca_check" check: RawPtr U8 -> I64 -> I64
```

Python calls `cinch_arrow.check(data)` and Rust `cinch_arrow::check(&data)`; each gets an
integer. Use this where the number is the answer. Where it means "refused", use the next form or
the one after, so that a caller who forgets to look still finds out.

### Bytes in, bytes out, under a limit

From cinch-compression:

```cinch
gzip-decompress: RawPtr U8 -> I64 -> I64 -> RawPtr U8 -> I64 -> [IO] I64
gzip-decompress input len max-out out cap =
  answer (gzip-within (bound max-out) (lent-bytes input len)) out cap

answer: Result InflateError Bytes -> RawPtr U8 -> I64 -> [IO] I64
answer r out cap = case r of
  Ok b -> lent-out b (lent-at out) cap
  Err e -> wrapping-sub-i64 0 (code e)
```

The function returns one number, `n`, and the loaders do the rest:

| `n` | meaning | Python | Rust |
| --- | --- | --- | --- |
| 0 to `cap` | `n` bytes are in the buffer | returns `bytes` | `Ok(Vec<u8>)` |
| over `cap` | nothing written; `n` bytes are needed | calls again with that much room | the same |
| negative | refused, with code `-n` | raises `CinchError`, its `code` set | `Err(Error { code })` |

`lent-out` gives the first two rows by itself. The buffer starts at four times the input's length
and 256 bytes, so an answer longer than that costs a second run of the whole function
([gaps.md](gaps.md), g11).

### Accept or refuse (*untested*)

From cinch-protobuf, whether bytes are a message of a given type:

```cinch
validate input len set set-len name name-len out cap =
  case read (lent-bytes input len) (lent-bytes set set-len) (lent-bytes name name-len) of
    Refused e -> wrapping-sub-i64 0 e
    Got _ _ -> 0
```

`out` and `cap` are there although nothing is ever written: they are what tells the loaders that
a negative number is a refusal, to be raised or returned as `Err`. Success is an empty byte
string. Give a signature check this form and not a number to test: then a caller who ignores the
result cannot take a bad signature for a good one.

### A text (*untested*)

Text crosses as its UTF-8 bytes. Name the parameter `text` or `name`, or end its name in
`-text` or `-name`, and Python passes a `str` as it is. Under any other name a `str` is a TypeError,
so that a file's name is never taken for its contents. A path to a file goes in a parameter named
`path` or ending in `-path`. Rust passes a `&str` under any name. Your module turns the bytes into a
`String`, which checks them. From cinch-protobuf, the name of a
message's type, where 3 is the code for "no message of that name":

```cinch
case string/from-bytes name of
  None -> Refused 3
  Some full -> read-as pool (pool-message-named pool full) b
```

For a text answer, give `string/to-bytes` of it and say in the documentation that it is UTF-8.

### Several inputs

Each byte string is its own pointer and length, in the order the caller gives them. From
cinch-compression, Zstandard with a dictionary:

```cinch
zstd-decompress-with-dictionary input len dictionary dictionary-len max-out out cap =
  given (zstd-result (zstd-decompress-dict (lent-bytes dictionary dictionary-len) (bound max-out) (lent-bytes input len))) out cap
```

Python sees `zstd_decompress_with_dictionary(input, dictionary, max_out)`.

### Shorter forms that need compiler patches

With patches 0062, 0063 and 0064 of the Cinch Patch Series, our changes to the compiler, an
export may take and return `Bytes` and `Bool` directly.
[examples/hexlify](../examples/hexlify/) is then the whole library:

```cinch
hexlify: Bytes -> Bytes
hexlify bytes = hex/encode-bytes bytes

foreign export ccall "hx_hexlify" hexlify: Bytes -> Bytes
```

and [examples/isleap](../examples/isleap/) is `I64 -> Bool`. Upstream's Cinch refuses both, so a
library that must build there uses the forms above.

## 3. Refusal codes

- a. Number them from 1, list them in the module's header, and repeat the table on the package's
  page. They are part of your interface: add codes, and do not renumber them.
- b. Give a code to each thing a caller would do differently. "It ends early" is worth its own
  code, since a caller may fetch more; six kinds of corruption are one.
- c. Write the function from your error type to its code as one `case` with every constructor
  named and no `_`, so that an error you add later stops the build until it has a code.
- d. A library of several formats uses one table for all of them.

## 4. Limits

- a. If a small input can make a large answer, take the most bytes to give back as an argument,
  and check it before allocating, not after.
- b. Say what happens without a limit. cinch-compression reads a negative one as "none".
- c. An export runs on the caller's stack, so recursion as deep as the input says can end the
  caller's program. Bound the depth, and refuse past it with a code. A loop over the input's bytes can
  keep a stack frame a step too: test with many megabytes on a 2 MiB stack.
- d. A Cinch fault stops the whole process, not the call. Whatever the bytes, a function given
  untrusted input should end in an answer or a code.

## 5. Write the cases

One directory, with `cases.json` and the files it names:

```json
{"cases": [
  {"name": "gzip/text", "export": "gzip_decompress", "args": [{"file": "text.gz"}, -1], "output_len": 195018, "output_sha256": "be4a..."},
  {"name": "gzip/cut", "export": "gzip_decompress", "args": [{"file": "cut.gz"}, -1], "error": 2},
  {"name": "check/file", "export": "check", "args": [{"file": "file.bin"}], "returns": 0}
]}
```

An argument is a file's bytes, `{"hex": "00ff"}`, or an integer, true or false; an answer is one
of the three shown. [project/cases/check.py](../project/cases/check.py) says the rest.

- a. Take the expected answers from another implementation or from the format's own description,
  never from your library's output. Say in the file which. If your function writes a format, have
  another library read the answer back before you write its hash down.
- b. For each function: one ordinary input, the empty input, each refusal code, an answer
  exactly at the limit and one byte past it, and one answer over four times its input's length,
  which is what makes the loaders call twice.
- c. If no case can call a function, say so beside `cases`:
  `"uncovered": {"random_bytes": "its answer differs from call to call"}`.

## 6. Look for the known mistakes

```bash
python3 project/cases/lint.py cinch-compression.cinch conformance/routes
```

It takes well under a second, needs only Python, and reports mistakes that have each cost
somebody a build. Run it before every one. A fault makes it exit 1; a warning may be what you
meant. It is not a type checker: a clean run does not say that the library builds.

## 7. Write package.toml, and credit your sources

`package.toml` is Cinch's own manifest, with a `[publish]` table for what PyPI and crates.io ask
([project/README.md](../project/README.md), "Publishing to PyPI and crates.io").

- a. **Your own licence** goes in `license`, as an SPDX expression, and `license-file`.
- b. **What you followed or copied.** If your code follows another project's source, that
  project's terms travel with it: name it in your NOTICE, keep its licence text in your tree, and
  list both files under `notices`. If its licence differs from yours, `license` names both:
  `Apache-2.0 AND bzip2-1.0.6`. Code written from a specification alone owes no licence, and the
  NOTICE should say that it was; compare it with the comment at the top of each module.
- c. **Other Cinch packages you compile in.** Put each one's licence and NOTICE in a directory
  named for it, and name the directory that holds them in `CINCH_PACKAGE_CREDITS`.
- d. **The runtime and the standard library** are credited for you.
- e. **The package's page** (`readme`) is for someone who has never heard of Cinch: what the
  functions do, one call in each language, the codes, the limits, and which systems it runs on.

## 8. Build, install, and test what you would publish

```bash
cinch-project --stage STAGE --root . --out OUT --opt 2 \
  --make-pypi OUT/pypi --make-cargo OUT/cargo cinch-compression.cinch
```

STAGE is a built Stage 3. Build `cinch-project` from the same checkout of this repository as the
rest: an older one does not find the newer `route/` modules. Give the first build 4 GB of memory:
one stopped at 3 GB, probably because it also compiles the standard library for a shared library.

The first time, build with `--route python` alone and run the cases against that wheel: it is the
shorter way to a first mistake. Then test the packages, not the build tree, as a user would meet
them:

- a. **Python:** a new virtual environment holding only the wheel, then
  `CINCH_LEAK_CHECK=1 python project/cases/check.py cinch_compression conformance/routes`.
- b. **Rust:** a new crate depending on the unpacked `.crate` files, whose `main.rs` is
  [project/cases/check.rs](../project/cases/check.rs), run with the same directory and setting.
  Its first lines name what it depends on.
- c. The two print the same lines. Compare them, and look for `leaked=0` in the last.

The library is done when every case passes from both languages, nothing leaks, and the two agree.
