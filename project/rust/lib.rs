//! The crate root of a Cinch library's crate, the same file for every library: the crate's
//! Cargo.toml names it (`[lib] path = ".../project/rust/lib.rs"`). Each function is one of
//! the program's `foreign export`s, bound when the crate compiles from the manifest the build
//! script had cinch-project write (`CINCH_EXPORTS`), by `cinch_exports::library!`; nothing is
//! written per library. The functions, their arguments and their documentation are the
//! program's own: `cargo doc` shows them.
cinch_exports::library!();
