# What crosses each route, and how to build it

Every type the four routes pass, in each direction, with what the other side receives, the
conversion rules, and how a Cinch program constructs the value it passes. The routes
themselves are in [cross-language.md](cross-language.md); what a program writes and what a
build does is in project/README.md, "Routes" and "Calling Rust and Python".

Each row names its test. Three files hold them, all run by
`python3 infra/stage3.py routes --patched`:

- **types**: `routes/types.cinch`, a check printed as `ok NAME`, for the crates and pypi routes.
- **refused**: a file of `routes/refused/`, whose build or run must fail with a message naming
  the import.
- **exports**: `routes/exports/`, an export of `route-exports.cinch` called from Rust
  (`check.rs`) and from Python (`check.py`), the two printing the same answers; lines starting
  `py` are Python's alone.

A row marked *untested* has no such check yet.

## The declaration

```cinch
import route/held
import route/py     -- only for Python's own values (lists, dicts, keywords)

foreign import ccall "str::parse::<i64>" parse: Held -> [IO] I64
foreign import ccall "py:json.dumps(indent=, **)" dumps: Held -> I64 -> Held -> [IO] Held
```

The symbol names the function: a Rust path, or `py:` and a dotted Python name (`py:.name` is
a method of the first argument; a name no module holds is a builtin, `py:int`). A Rust
symbol `=PATH` names a value rather than a function: a constant or a unit enum variant,
declared with no parameters and converted as a result (`"=i64::MAX" m: [IO] I64`,
`"=std::cmp::Ordering::Less" less: [IO] Held`; types `=i64::MAX`, `=Ordering::Less`; refused
`rust-value-with-parameters`). The declared Cinch types choose each conversion. The symbol may
end in:

- **`(LIST)`**. For Python it binds the trailing parameters, in order, to keywords (`name=`), a
  sequence spread as positional arguments (`*`) or a mapping spread as keywords (`**`, last).
  For Rust it gives one Rust type per parameter, `_` to infer it, which pins a generic
  parameter rustc cannot infer (`impl AsRef<[u8]>`, `&Q` where `String: Borrow<Q>`).
- **`~tag`**, ignored but for telling two declarations of one function apart: one Python
  function read once as `I64` and once as `Held` (`py:operator.getitem~i64`).

A declaration is one line. Parameters are among `I8` to `I64`, `U8` to `U64`, `Isize`,
`Usize`, `F32`, `F64`, `Held`, `Given`, `Buffer` (Rust only); the result is one of those or `Unit`.

## Cinch to Rust (`crates`)

### Machine scalars

| declared | Rust parameter | rule | test |
|---|---|---|---|
| `I64` | `i64`, or a narrower integer | checked: one that does not fit stops the process | types `i32::abs(-5)`; refused `rust-argument-does-not-fit` |
| `I64` | `u64`, `usize` | the bits, unchecked: -1 is `u64::MAX` | types `u64::count_ones(-1)` |
| `I8` `I16` `I32` `U8` `U16` `U32` `U64` `Isize` `Usize` | that type, or any integer it fits | checked | types, one each |
| `F64` | `f64`, or `f32` (rounded) | | types `f64::powi`, `f32::sqrt~wide` |
| `F32` | `f32` or `f64` | | types `f32::sqrt(2.25)` |
| any integer | `bool` | nonzero is `true` | types `bool ^ bool` |
| `I64`, `U32`, `U64` | `char` | a Unicode scalar value, else the process stops | types `char::len_utf8`; refused `rust-char-not-scalar` |

Construct: a literal (`u8-add 250 10`, `(-128)` for a negative `I8`) or a value of that type.
Cinch has no `Bool` at the boundary: pass `0` or `1`.

### Held values, lent

A `Held` parameter is lent for the call: the Rust function borrows what the `Held` holds.

| Rust parameter | the `Held` holds | construct it with | test |
|---|---|---|---|
| `&str` | lent text, a `String`, bytes (checked UTF-8, else the process stops) | `with-text "abc" (\t -> f t)` | types `str::parse`; refused `rust-text-not-utf8` |
| `&[u8]` | lent bytes or text, a `Vec<u8>`, a `String` | `with-bytes b (\v -> f v)` | types `<[u8]>::len` |
| `&Path` | lent text or bytes, a `PathBuf` | `with-text "/tmp" ...` | types `Path::join` |
| `&T`, `&mut T` | a `T` a call returned | the call's result | types `Vec::push`, `HashMap::get` |
| `Option<&T>` (and `&str`, `&[u8]`, `&Path`) | as above, or nothing: `None` | `held-none` for `None` | types `Option::<&str>::unwrap_or`, `Option::<&i64>::copied` |

A `T` of the wrong type, an empty `Held` where no `Option` is taken, or one `Held` lent twice
in a call with one of them `&mut`, stops the process naming the import (refused
`rust-held-other-type`, `rust-held-empty`, `rust-lent-mutably-twice`). Lent text and bytes
live until the `with-text` or `with-bytes` callback returns, so a Rust function must not keep
them; a value a call returned lives until the program `release`s it.

### Given values, moved

A `Given` parameter (`g <- give h`, then the call) takes the value by value and leaves the
`Held` empty. Lent text becomes an owned `String`, lent bytes a `Vec<u8>`, either a `PathBuf`.

| Rust parameter | test |
|---|---|
| `String` from lent text | types `String::into_bytes` |
| `Vec<u8>` from lent text or bytes | types `String::from_utf8` |
| `T` a call returned (a cursor, a builder) | routes/calls.cinch, arrow-rs's reader |
| `PathBuf` from lent text | *untested* |

`give` is an action, so it is bound before the call (`g <- give h`), or wrapped:
`give-to (\g -> into-bytes g) t` in routes/types.cinch.

### Buffers, lent mutably

A `Buffer` parameter is lent `&mut` for the call: bytes the bridge owns, which the Rust
function writes and the program reads afterwards (`buffer-bytes`). `zeroes n` makes one of
`n` zero bytes. A Rust call declared to return `Buffer` gives its `Vec<u8>` as one, and any
other result that reads as bytes (`AsRef<[u8]>`: a `[u8; N]`, a typed array such as
hybrid_array's `Array<u8, N>`, a `String`) copied into one; an `Err` or `None` gives an empty
`Buffer`, the `Err` kept (types `u32::to_le_bytes`, `String::from_utf8 as a Buffer`). A result
that does not read as bytes fails to build (refused `rust-buffer-result-not-bytes`).
`release-buffer` drops it.

| Rust parameter | the `Buffer` holds | construct it with | test |
|---|---|---|---|
| `&mut [u8]` | a `Vec<u8>` | `zeroes n`, or a call's `Buffer` result | types `<[u8]>::copy_from_slice`, `<[u8]>::fill` |
| `&mut Vec<u8>` | a `Vec<u8>` | as above | types `Vec::<u8>::new and push` |

Cinch's own bytes are never lent mutably. Cinch treats them as immutable, and a view of
them (`with-bytes`) is a `Held`, which Cinch's types refuse where a `Buffer` is declared
(refused `rust-bytes-lent-mutably`). A Rust `&mut [u8]` parameter declared `Held` fails to
build, saying to declare it `Buffer` (refused `rust-mut-slice-declared-held`). The Python
route takes no `Buffer`: Python receives bytes as `Held`.

### Building a Rust value from Cinch

A Rust value is built by calling its own functions through the route:

- **A collection**: `"std::vec::Vec::<i64>::new"` gives a `Held`, `"...::push"` (`Held -> I64 ->
  [IO] Unit`) fills it by `&mut` (types `Vec::new and push`). A map the same way, a key given
  as `String` (types `HashMap::insert`).
- **A struct**: its constructor function, `"chrono::NaiveDate::from_ymd_opt"` (`I64 -> I64 ->
  I64 -> [IO] Held`); a field or method by path, a trait's by `<T as Trait>::f`
  (types `Datelike::ordinal`).
- **A held scalar**, for an `Option<&i64>` or `&i64` parameter: `"std::convert::identity::<i64>"`
  (types `Option::<&i64>::copied`).
- **A generic function**: its type arguments in the path, `"serde_json::from_str::<serde_json::Value>"`;
  a generic parameter by the type list, `"<sha2::Sha256 as sha2::Digest>::digest(&[u8])"`
  (types serde_json, sha2).

Rust has no keyword arguments, so the crates route has none; an optional Rust parameter is an
`Option<&T>`, given `held-none` for `None`.

## Rust to Cinch (`crates` results)

| Rust result | declared | Cinch receives | test |
|---|---|---|---|
| an integer | any integer type | checked: one that does not fit stops the process | types, every scalar row; the stop *untested* |
| `u64` into `I64` | `I64` | the bits | *untested* as a result |
| `f32`, `f64` | `F32`, `F64` | the value | types `f32::sqrt` |
| `bool` | an integer | 1 or 0 | types `i64::is_positive` |
| `char` | `I64`, `U32`, `U64` | its scalar value | types `char::from_u32(65)` |
| `&i64` and other borrowed scalars | the scalar | the value | types `Index::index`, `HashMap::get` |
| `Option<S>` | the scalar's | `None` is the failure value | types `checked_add`, `char::from_u32(0xD800)` |
| `Result<S, E>` | the scalar's | `Err` is the failure value, kept for `route-error` | types `str::parse("12x")` |
| `String`, `&str` | `Held` | a `String` (a `&str` copied): `held-text`, `held-bytes` | types `to_uppercase`, `trim` |
| `Vec<u8>`, `&[u8]` | `Held` | a `Vec<u8>`: `held-bytes` | types `as_bytes`, `into_bytes` |
| `PathBuf` | `Held` | `held-text` reads it | types `Path::join` |
| any `T`, `&T` where `T: Clone` | `Held` | `T` (a borrow cloned) | types serde_json `Index`, chrono |
| `Option<T>`, `Result<T, E>` | `Held` | `T`, or an empty `Held` (`held-ok` False), `Err` kept | types `from_ymd_opt`, `parse_from_str`, `from_utf8` |
| `()`, `Result<(), E>` | `Unit` | nothing; an `Err` kept | types `remove_file` |

The failure values: `failed-i64` (`I64`'s minimum) for `I64` and the other signed types'
minimum, the unsigned types' maximum, NaN for floats. A failure value can also be a real
answer, so a program that must tell them apart reads `route-error` (it reports each error once).

## Cinch to Python (`pypi`)

| declared | Python receives | test |
|---|---|---|
| any integer type | `int` | types `operator.add`, `operator.add~u64` |
| `F32`, `F64` | `float` | types `math.sqrt` |
| `Held`, lent text | `str` | types `str.upper` |
| `Held`, lent bytes | `bytes` | types `bytes.hex` |
| `Held`, a Python object | the object | types throughout |
| `Held`, a Rust `Vec<u8>` | `bytes` | types sha2 into `bytes.hex` |
| `Held`, a Rust `String`, `i64`, `f64` | `str`, `int`, `float` | *untested* |
| `Held`, empty (`held-none`, a failed call) | `None` | types `sorted(key=None)` |
| `Held`, `omit` | the keyword left out | types `sorted(xs, reverse=True)` |
| `Given` | as `Held` | *untested* for Python |

`route/py` builds Python's own values from Cinch; each is a `Held` the program releases:

| Python value | construct it with | test |
|---|---|---|
| `True`, `False` | `py-bool True` | types `operator.not_` |
| `int`, `float` as objects | `py-int 5`, `py-float 0.5` | *untested* (scalars pass directly) |
| `str`, `bytes` (copies) | `py-str "x"`, `py-bytes b` | types `str.join`, `numpy.array(dtype=)` |
| `list` | `py-list-i64 [1, 2]`, `py-list-f64`, `py-list-text`; `py-list-held` of objects | types `sum`, `math.fsum`, `str.join`; `py-list-held` *untested* |
| `tuple` | `py-tuple list` | types `py-tuple` |
| `dict` of `str` keys | `kwargs`, then `kw-i64 d "k" 1`, `kw-text`, `kw-bool`; `kw-f64`, `kw-held` | types `py-key`, `json.dumps(**)`; `kw-f64`, `kw-held` *untested* |
| numpy array | `"py:numpy.array(dtype=)"` over a list; `"py:numpy.frombuffer(dtype=)"` over `with-bytes` | types numpy rows |
| pyarrow array | `"py:pyarrow.array(type=)"` over a list, the type from `"py:pyarrow.int16"` | types `pyarrow.array(type=)` |
| `None` | `held-none` | types `sorted(key=None)` |

A Python value is also any object a call returned, so a program reaches the rest of Python by
declaring the constructor it needs.

## Keyword arguments

```cinch
foreign import ccall "py:int(base=)" int-base: Held -> I64 -> [IO] I64
foreign import ccall "py:sorted(key=, reverse=)" sorted: Held -> Held -> Held -> [IO] Held
foreign import ccall "py:json.dumps(indent=, **)" dumps: Held -> I64 -> Held -> [IO] Held
foreign import ccall "py:max(*)" largest: Held -> [IO] I64
foreign import ccall "py:.split(maxsplit=)" split: Held -> I64 -> [IO] Held

main = do
  n <- with-text "ff" (\t -> int-base t 16)                  -- int("ff", base=16)
  skip <- omit
  yes <- py-bool True
  xs <- py-list-i64 [3, 1, 2]
  s <- sorted xs skip yes                                     -- sorted(xs, reverse=True)
  extra <- kwargs
  _ <- kw-bool extra "sort_keys" True
  j <- dumps obj 0 extra                                      -- json.dumps(obj, indent=0, sort_keys=True)
  ...
```

| case | what happens | test |
|---|---|---|
| a fixed keyword, typed | passed as `name=value`, converted by its declared type | types `int(base=16)`, `pyarrow.compute.sum(min_count=0)` |
| a keyword-only parameter | as any keyword | types `sorted(reverse=)` |
| an optional keyword left to Python's default | give it `omit`, or leave it out of the declaration | types `sorted(xs, reverse=True)`, `json.dumps(obj)` |
| `None` | give it `held-none` | types `json.dumps(indent=None)` |
| keywords chosen at run time | a `**` parameter given a `kwargs` dict | types `json.dumps(**)` |
| no extra keywords | `omit` for `**` | types `json.dumps(obj, indent=1)` |
| a sequence as positional arguments | a `*` parameter | types `max(*xs)` |
| a method's keyword | `py:.name(key=)`, the object first | types `split(maxsplit=1)` |
| an unknown keyword | Python's TypeError, kept for `route-error`; the failure value | types `int(bse=16)` |
| a keyword of the wrong type | as above | types `int(base="x")` |
| a keyword named twice (fixed and `**`) | TypeError "got multiple values", kept | types `named twice` |
| `omit` as a positional argument | TypeError, kept | types `omit as a positional` |
| a list naming a keyword twice, a non-name, `**` not last, more items than parameters, a method with no object, an unclosed list | the build fails, naming the import | refused `py-*` |

Python decides what a keyword accepts: `sorted(reverse="yes")` is accepted, since it reads
any truthy object. A keyword name is an ASCII identifier.

## Python to Cinch (`pypi` results)

| Python result | declared | Cinch receives | test |
|---|---|---|---|
| `int` | `I64` | taken modulo 2^64: `1 << 64` is 0, `1 << 63` is `I64`'s minimum | types `lshift` |
| `int` | any other integer type | checked: out of range gives the failure value, OverflowError kept | types `neg~i8`, `add~u64` |
| `bool` | an integer | 1 or 0 | types `operator.not_` |
| `float` | `F32`, `F64` | the value | types `math.sqrt` |
| `None` | a scalar | the failure value | types `dict.get` |
| `None` | `Held` | held: `held-ok` True, `py-is-none` True | types `list.sort` |
| any object | `Held` | held | types throughout |
| `str` | `Held` | `held-text` gives it; `held-bytes` its UTF-8 | types `str.upper` |
| `bytes`, `bytearray`, `tobytes()` (numpy) | `Held` | `held-bytes` gives them; `held-text` only if UTF-8 | types `fromhex`, numpy |
| other objects | `Held` | `held-text` gives `str()` | *untested* |
| a list or tuple | `Held` | `py-len`, `py-item-i64`; `py-item-f64`, `py-item` | types `py-item-i64`; the other two *untested* |
| a dict | `Held` | `py-key d "k"` (KeyError: an empty `Held`, kept) | types `py-key` |
| an exception | any | the failure value or an empty `Held`, the exception kept for `route-error` | types `truediv(1, 0)` |
| `Unit` declared | | dropped | types via route/py's `kw-*` |

## The export routes: Rust and Python calling Cinch

A library's `foreign export`s are called from Rust as `crate::name(...)` and from Python as
`module.name(...)` (project/README.md, "Routes"). Stage 3 admits fixed-width scalars, `Unit`,
pointers and `#[repr(C)]` aggregates at the boundary; the routes pass these:

| Cinch export | Rust passes | Python passes | test |
|---|---|---|---|
| `I8` to `I64`, `U8` to `U64` | that type | `int` (or `bool`) in range, else OverflowError; a `float` is TypeError | exports `next_*`; `py next_i8(128)`, `py next_i64(1.5)` |
| `Isize`, `Usize` | `i64`, `u64` | `int`, as `I64`, `U64` | exports `next_isize`, `next_usize` |
| `F32`, `F64` | `f32`, `f64` | `int` or `float` | exports `half_*` |
| `RawPtr U8` then an integer: one byte string | `impl AsRef<[u8]>`: `&str`, `String`, `&[u8]`, arrays | `bytes`, `bytearray` or another buffer; a `str` (UTF-8, strict) where the parameter is named `text` or `name`, or ends so, a `str` or a path where it is `path` or ends so, and otherwise TypeError | exports `byte_sum`, `chars`; project/python/test_cinch_library.py |
| `() -> T` | no argument | no argument | exports `answer` |
| result `Unit` | `()` | `None` | exports `nothing` |
| last parameters `out: RawPtr U8`, `cap: I64`, result `I64`: bytes through a lent buffer (`route/lent`) | `Result<Vec<u8>, Error>` | `bytes`, or `CinchError` | the ports' `run.py exports` |
| result `{ status: I64 \| status <= 0 }`: accepted, or refused with a code | `Result<(), Error>` | `None`, or `CinchError` | the ports' `run.py exports` |
| several parameters | in order | in order, or by the Cinch parameter's name | exports `mix`; `py mix(a=1, ...)` |
| a bare `RawPtr` | an `unsafe fn` taking `*mut c_void` | an address | *untested* |

Every export runs on the caller's thread and may be called from several threads at once
(project/README.md, "Library mode"; *untested* here, tested by the embed bench). The bytes a
call lends are read during the call only.

## Not supported, and the nearest way

- **A Rust parameter `Option<T>` by value**, or any `T` a `Given` cannot hold as is: an
  `Option<T>` result is flattened (a `Some` held as `T`), so no `Held` holds an `Option`.
  Nearest: a function taking `Option<&T>`.
- **A Rust result `Option<&T>` of a non-scalar `T`** (`serde_json::Value::get`): rustc
  refuses the instantiation. Nearest: `Index::index`, or an accessor returning an owned value.
- **A Rust `&[i64]` or other non-byte slice parameter**: nearest, the `Vec<i64>` itself, `&Vec<i64>`.
- **A callback, an iterator, a struct by value across C**: nearest, a crate function that
  takes or returns the whole thing held.
- **A Rust panic** stops the process (the bridge builds with `panic = "abort"`): an index out
  of bounds included. Nearest: the function's checked form (`get`, `checked_*`).
- **`Bool`, `String`, `Bytes`, `Int`, `Nat` declared at a route import**: refused (refused
  `unknown-type`). Pass `0`/`1`, lend text and bytes with `with-text`/`with-bytes`, pass a
  machine integer.
- **An export returning text or bytes**: no route passes a byte-string result yet. Nearest,
  an export of the length and one of the byte at an index, or an export writing to a path the
  caller names.
- **An export taking `Bool`, `String` or `Bytes`**: refused by Stage 3 (reference/15);
  *untested* here.
- **A non-ASCII Python keyword name**: refused by the declaration list; nearest, `**` with a
  `kwargs` dict.
- **A `Held` across threads**: a `Held` is used on the thread that made it; *untested*.
- **Releasing by reference counting**: the program `release`s each `Held` it gets.

## Untested rows

Collected from above: `Given` to a Rust `PathBuf`; a `u64` Rust result into `I64`; a Rust
integer result that does not fit its declared type (the process stops); a held Rust
`String`, `i64` or `f64` passed to Python; `Given` to Python; `py-int`, `py-float`,
`py-list-held`, `kw-f64`, `kw-held`, `py-item-f64`, `py-item`; `held-text` of a Python object
that is not text; an export with a bare `RawPtr`; exports called from several threads (the
embed bench covers it for cinch-arrow); a `Held` used on another thread; an export declared
with `Bool`, `String` or `Bytes`.
