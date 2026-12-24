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

## g1. A port finds the route's sources only through a symlink

- **Needed:** a port's `routes/crates/Cargo.toml` roots the bridge at
  `../../project/route/bridge.rs` and depends on `../../project/route` (features `python`)
  and `../../project/route/macros`, as this repository's own `routes/crates` does.
- **What happens:** those paths resolve only inside this repository's tree. A port's tree
  has no `project/`.
- **Workaround in use:** each port's `infra/run.py` links the driver's source directory into
  the shipped tree before a routes build, `ln -sfn /var/lib/cinch-arrow/work/tree/project
  project` (the port's `conf.ROUTE_PROJECT`).
- **Smallest change:** cinch-project supplies the route's path, so a port's manifest names
  none. It takes `--route-dir DIR`, defaulting to the `route/` beside its own sources, and
  builds the bridge from there. A port's manifest then lists only its own crates. An
  environment variable alone does not suffice, because a cargo manifest cannot read one in a
  path: the driver would still have to write the path in.

## g4. The `pypi` route cannot read a module attribute without calling it

- **Needed:** values a Python program reads as module attributes and passes on, such as
  `flatbuffers.packer.uoffset` and `flatbuffers.number_types.Int16Flags`, which the code
  `flatc --python` generates passes to `encode.Get` and `Table.Get`.
- **What happens:** every `py:` import is a call. No declaration names an attribute itself.
- **Workaround in use:** `py:importlib.import_module` and `py:getattr`, the names passed as
  `py-str` values (cinch-flatbuffers `bench/routes.cinch`, `py-read`).
- **Smallest change:** a declaration form for an attribute read without a call, such as
  `foreign import ccall "py:=flatbuffers.packer.uoffset" uoffset: [IO] Held`, or `route/py`
  exporting `py-attr: String -> String -> [IO] Held` (module, name).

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

## g6. The `crates` route cannot lend a mutable byte buffer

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
- **Smallest change:** a `with-bytes-mut` lending a Cinch `Bytes` as `&mut [u8]` for the
  callback, its writes visible to the caller afterwards, and a result's borrow of it ending
  with the callback (as in g5).

## g7. A typed array result cannot be read as bytes

- **Needed:** `ml_dsa::VerifyingKey::<MlDsa44>::encode(&self) -> EncodedVerifyingKey<MlDsa44>`,
  a `hybrid_array::Array<u8, N>`, read as the encoded public key.
- **What happens:** the route holds the array, but `held-bytes` reads only `Vec<u8>`, `Box<[u8]>`
  and the like, so the bytes cannot be had.
- **Workaround in use:** `verifying_key_bytes_44` and its 65 and 87 twins in cinch-ml-dsa's
  `competitors/`, `vk.encode().to_vec()`.
- **Smallest change:** `held-bytes` accepting anything `AsRef<[u8]>`, which `Array<u8, N>` and
  `[u8; N]` are.

## g8. A Rust enum variant as a value

- **Needed:** ruzstd's compressor, `ruzstd::encoding::compress_to_vec(source: impl Read,
  level: CompressionLevel) -> Vec<u8>`, where `CompressionLevel` is an enum (`Uncompressed`,
  `Fastest`, `Default`, `Better`, `Best`), so a Rust-native Zstandard compressor can be timed
  beside the C one (cinch-compression).
- **What happens:** a declaration names a function or a method by path; a unit enum variant
  such as `ruzstd::encoding::CompressionLevel::Fastest` is neither, and no route type builds
  one. The same holds for any API taking a fieldless enum (bzip2's `Compression` is a struct
  with a `new`, and works).
- **Workaround in use:** none. cinch-compression's triage times Zstandard compression against
  the `zstd` crate (a C binding, named as a variant) and Python only, and says so.
- **Smallest change:** a declaration form for a unit variant, as for a constant:
  `foreign import ccall "ruzstd::encoding::CompressionLevel::Fastest" fastest: [IO] Held`,
  the route emitting the variant as a value where it now emits a call.

## g9. A plain struct with public fields and no constructor, and a tuple result

- **Needed:** zlib-rs's `InflateConfig { window_bits }` and `DeflateConfig`, plain structs
  with public fields and no constructor taking them, passed to `decompress_slice` and
  `compress_slice` (g6), whose result is a tuple of a borrowed slice and an enum
  (cinch-compression).
- **What happens:** there is no path to call; `Default::default` gives only window bits 15.
  A tuple result has no route type.
- **Workaround in use:** flate2, as under g6.
- **Smallest change:** a struct literal for a plain struct whose fields are all route types,
  such as `foreign import ccall "zlib_rs::inflate::InflateConfig{window_bits}" inflate-config:
  I32 -> [IO] Held`; and a tuple result coming back as a `Held` with accessors by position.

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

