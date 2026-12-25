# Gaps in the routes

The bindings backlog: calls a Cinch program needed to make through the `crates` and `pypi`
routes (project/README.md, "Calling Rust and Python") that the routes cannot yet express
cleanly. Each entry gives the call that was needed, what the route does with it now, the
workaround in use, and the smallest change that would close it. A port that meets a gap
works around it within the routes, never with a hand-written C-ABI shim, and adds the gap
here.

The ids follow the routes-model review of cinch-protobuf and cinch-flatbuffers, 2026-12-23.
g2 and g3 from that review are Stage 3 limits rather than the routes', and are in the Cinch
Patch Series' friction log as 47 and 48. cinch-ml-dsa met 48 too: a `Held` a function of
another module returns cannot be bound in the entry, so its route declarations live in
`compare.cinch` itself. cinch-slh-dsa met a sharper form: in an entry that does not call
`route/py`'s `py-item`, binding any `Held` in a `do` block (`rk <- with-bytes a (\x ->
rs-keygen p x)`, declarations in the entry or in another module alike) fails in Stage 3's
runtime-ir with "polymorphic or aggregate let needs runtime lowering"; adding one `py-item`
call anywhere in the entry makes the same functions compile (cinch-slh-dsa at e7e8c62,
2026-12-23). That evidence belongs with friction 48.

## g1. A port finds the route's sources only through a symlink (closed)

- **Needed:** a port's `routes/crates/Cargo.toml` roots the bridge at
  `../../project/route/bridge.rs` and depends on `../../project/route` and
  `../../project/route/macros`, which resolve only where the tree holds `project/`.
- **Closed by** the porting kit's source overlay: a port's `port.json` names
  `"sources": {"cinch-bindings": {"ship": ["project"]}}`, and the kit lays cinch-bindings'
  `project/` at the root of the shipped tree, so those paths resolve with nothing linked.
  cinch-arrow, cinch-flatbuffers, cinch-protobuf, cinch-parquet and cinch-slh-dsa build their
  routes so. A port that still links `project` by hand moves to the overlay and deletes the
  link.

## g4. The `pypi` route cannot read a module attribute without calling it

- **Needed:** values a Python program reads as module attributes and passes on, such as
  `flatbuffers.packer.uoffset` and `flatbuffers.number_types.Int16Flags`, which the code
  `flatc --python` generates passes to `encode.Get` and `Table.Get`.
- **What happens:** every `py:` import is a call. No declaration names an attribute itself.
- **Workaround in use:** `py:importlib.import_module` and `py:getattr`, the names passed as
  `py-str` values (cinch-flatbuffers `bench/routes.cinch`, `py-read`).
- **Smallest change:** a declaration form for an attribute read without a call,
  `foreign import ccall "py:=flatbuffers.packer.uoffset" uoffset: [IO] Held`: the `=` the
  `crates` route already reads as a value (`=PATH`, g8), so both routes name a value one
  way. This is the intended notation.

## g5. A Rust function whose result borrows a lent buffer cannot be called by path

- **Needed:** `flatbuffers::root::<Monster>(&[u8]) -> Result<Monster<'_>, InvalidFlatbuffer>`,
  then reads through the verified table, once per pass over a buffer `with-bytes` lends.
- **What happens:** the result borrows the lent buffer. A `Held` holds only owned
  (`'static`) values, so the call has no route type.
- **Workaround in use:** a plain Rust function in the port's `competitors/`,
  `verified_work(&[u8], bool) -> i64`, verifies and reads, and the program calls it through
  the `crates` route. It is the function a Rust program would write around the crate, so the
  comparison stays fair. A function returning an owned value, such as prost's `decode`, needs
  no such function.
- **Smallest change:** a borrowed result scoped to the `with-bytes` callback, released when
  the callback returns. Low priority: the workaround is ordinary Rust.

## g6. The `crates` route cannot lend a mutable byte buffer (closed)

- **Needed:** any Rust API that writes into a caller's `&mut [u8]`.
  `<shake::Shake128 as ExtendableOutput>::digest_xof(&[u8], &mut [u8])`, the one-call SHAKE of
  the `shake` crate (RustCrypto/XOFs, where `sha3` 0.12 moved SHAKE), for cinch-ml-dsa; and
  zlib-rs's one-shot `zlib_rs::inflate::decompress_slice(output: &mut [u8], input: &[u8],
  config: InflateConfig) -> (&mut [u8], ReturnCode)` and `deflate::compress_slice`, for
  cinch-compression. `Read::read`, `XofReader::read` and `fill_bytes` have the same shape.
- **What happens:** `Lend` is implemented for `&[u8]` only, so the bridge does not compile
  (`the trait bound &mut [u8]: Lend<'_> is not satisfied`).
- **Workaround in use:** cinch-ml-dsa: two lines in its `competitors/`, `shake128(&[u8],
  usize) -> Vec<u8>`, allocating the buffer and squeezing into it, as a Rust program would.
  cinch-compression: flate2 with its `zlib-rs` backend through its `Read` adapters over a
  `Cursor<Vec<u8>>` (`triage/triage.cinch`), which runs zlib-rs plus flate2's adapter and a
  copy, so the competitor is a little slower than zlib-rs called directly and the record
  names it flate2. zlib-rs's calls also need g9.
- **Closed by** `Buffer`, bytes the bridge owns, lent as `&mut [u8]` or `&mut Vec<u8>`:
  `zeroes n` makes one, a Rust call may return one, `buffer-bytes` reads the writes back
  (docs/route-types.md, "Buffers, lent mutably"). Cinch's own bytes are never lent so: a
  `with-bytes` view is a `Held`, which Cinch's types refuse where `Buffer` is declared
  (refused `rust-bytes-lent-mutably`), and a `&mut [u8]` parameter declared `Held` does not
  build (refused `rust-mut-slice-declared-held`). cinch-ml-dsa can call `digest_xof` by path;
  cinch-compression lends a `Buffer` to its zlib-rs functions (g9).

## g7. A typed array result cannot be read as bytes (closed)

- **Needed:** `ml_dsa::VerifyingKey::<MlDsa44>::encode(&self) -> EncodedVerifyingKey<MlDsa44>`,
  a `hybrid_array::Array<u8, N>`, read as the encoded public key.
- **What happens:** the route holds the array, but `held-bytes` reads only `Vec<u8>`, `Box<[u8]>`
  and the like, so the bytes cannot be had.
- **Workaround in use:** `verifying_key_bytes_44` and its 65 and 87 twins in cinch-ml-dsa's
  `competitors/`, `vk.encode().to_vec()`.
- **Closed by** a result declared `Buffer`: anything `AsRef<[u8]>` is copied into one, as
  `.to_vec()` copies it, so `VerifyingKey::<MlDsa44>::encode` is called by path, declared
  `Held -> [IO] Buffer`, and read with `buffer-bytes` (docs/route-types.md, "Buffers, lent
  mutably").

## g8. A Rust enum variant as a value (closed)

- **Needed:** ruzstd's compressor, `ruzstd::encoding::compress_to_vec(source: impl Read,
  level: CompressionLevel) -> Vec<u8>`, where `CompressionLevel` is an enum (`Uncompressed`,
  `Fastest`, `Default`, `Better`, `Best`), so a Rust-native Zstandard compressor can be timed
  beside the C one (cinch-compression).
- **Closed by** the value form `=PATH`: `foreign import ccall
  "=ruzstd::encoding::CompressionLevel::Fastest" fastest: [IO] Held` reads the variant, and any
  constant (`=i64::MAX` as `I64`), with no parameters, converted as a result
  (docs/route-types.md, "The declaration"; types `=i64::MAX`, `=Ordering::Less`).

## g9. A plain struct with public fields and no constructor, and a tuple result

- **Needed:** zlib-rs's one-shot `zlib_rs::inflate::decompress_slice(output: &mut [u8], input:
  &[u8], config: InflateConfig) -> (&mut [u8], ReturnCode)` and `deflate::compress_slice`, for
  cinch-compression: `InflateConfig { window_bits }` and `DeflateConfig` are plain structs with
  public fields and no constructor taking them, and the result is a tuple whose slice borrows
  the output buffer.
- **What happens:** there is no path to call for the struct; `Default::default` gives only
  window bits 15. A tuple result has no route type, and a slice borrowing a lent `Buffer`
  cannot be held (as in g5).
- **Workaround in use:** two plain functions in cinch-compression's `competitors/`, idiomatic
  zlib-rs use: the config built, the one-shot call made into a `Buffer` the route lends (g6),
  the written length returned. A record timing zlib-rs says its timings include them.
- **Smallest change, waiting for a second consumer:** a struct literal form,
  `"zlib_rs::inflate::InflateConfig{window_bits}"` declared `I32 -> [IO] Held` (`{a, ..}`
  filling the rest from `Default`), and a tuple result read by position, a borrowed slice of
  a `Buffer` argument as its length. With one consumer, whose wrapper is ordinary Rust, the
  route waits.

## g10. A slice of slices cannot be lent

- **Needed:** RustCrypto `slh-dsa` 0.2.0's
  `SigningKey::<P>::slh_sign_internal(&self, msg: &[&[u8]], opt_rand: Option<&[u8]>)` and
  `VerifyingKey::<P>::slh_verify_internal`, the crate's only way to HashSLH-DSA (the caller
  frames `1 || len(ctx) || ctx || OID || PH(M)` as a list of parts). Any API taking
  `&[&[u8]]` or `&[&str]` has the same shape.
- **What happens:** `with-bytes` lends one `&[u8]`; no route type lends a list of them.
- **Workaround in use:** none. cinch-slh-dsa (parked 2026-12-23) round-trips pre-hash
  signatures with pqcrypto only and says the crate was not compared there.
- **Smallest change:** a `with-bytes-list` lending a `List Bytes` as `&[&[u8]]` for the
  callback. Low priority: one port, parked.


## g11. An answer over four times its input is computed twice

- **Needed:** decompression, where an answer is often more than four times its input: a megabyte
  of zeros is a few dozen bytes of Zstandard.
- **What happens:** an export that lends its answer out (`out`, `cap`, route/lent) is called
  first with room for four times the bytes given it and 256 more. When that is too little it
  writes nothing and says what it needs, and the loader or the macro calls it again, so the
  whole answer is computed a second time. The result is right; the time is double.
- **Workaround in use:** none. cinch-compression's page tells its users.
- **Smallest change:** a result the library allocates and the caller releases, which a `Bytes`
  result already is, with patches 0062 and 0064 (docs/callable.md, "Shorter forms"). On plain
  Cinch, the same through `route/lent`: the export keeps the finished answer and hands over a
  handle, which the loaders read once and release.

## g12. A function that only accepts or refuses must declare a buffer it never fills

- **Needed:** `verify` in cinch-ml-dsa and cinch-flatbuffers, `validate` in cinch-protobuf: no
  answer but a refusal, raised or returned as `Err`.
- **What happens:** the loader and the macro take a negative number for a refusal only when the
  export has `out` and `cap`. Without them a caller gets a plain integer, and one who does not
  look at it takes a bad signature for a good one.
- **Workaround in use:** all three declare `out` and `cap`, never write there, and return 0, so
  success is an empty byte string.
- **Smallest change, under way (2026-12-24):** a form of its own for such an export, giving
  `None` in Python and `Ok(())` in Rust.

## g13. A route case cannot give a file's path

- **Needed:** `sum` in cinch-arrow, which maps the file whose path it is given.
- **What happens:** a case's argument is a file's bytes, bytes in hex or a number. The path of a
  case's own file differs from one machine to the next, so it cannot be written down.
- **Workaround in use:** the cases only refuse; a bench checks the sum.
- **Smallest change:** an argument `{"path": NAME}`, the full path of that file in the case
  directory, as bytes, in project/cases/check.py and check.rs.
