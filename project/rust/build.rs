//! The build script of a Cinch library's crate, the same file for every library: the crate's
//! Cargo.toml names it (`build = ".../project/rust/build.rs"`), and nothing is written per
//! library. It runs cinch-project's `rust` route on the program the crate is named for,
//! `<package name>.cinch` beside the crate's Cargo.toml, into `OUT_DIR`, and links the static
//! library that builds; the crate root (lib.rs) binds the exports from the manifest beside it.
//!
//! Where the driver and its compiler are is configuration of the host, not of the crate:
//! `CINCH_PROJECT`, the cinch-project executable, and `CINCH_STAGE`, the Stage 3 directory it
//! builds with (`build/bootstrap/stage3`), are required; `CINCH_OPT` is the optimisation level
//! (2 unless set). cinch-bindings' project/README.md, "Routes", has the rest.
//!
//! A crate `cinch-project --make-cargo` packs carries the library already built, under
//! `prebuilt/<target>/` beside its Cargo.toml (`lib<name>.a` and its exports manifest), and
//! this script links that instead, needing neither the driver nor a compiler: the crate as
//! crates.io serves it. A target it carries no library for is refused, naming those it has.
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

fn need(var: &str) -> String {
    env::var(var).unwrap_or_else(|_| {
        panic!("{var} is not set: a Cinch library's crate builds with cinch-project (CINCH_PROJECT) and a Stage 3 directory (CINCH_STAGE)")
    })
}

/// Every Cinch source under `dir`, for cargo to rerun this script when one changes; build
/// output and hidden directories are left out.
fn sources(dir: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if !name.starts_with('.') && !["target", "build", "scratch"].contains(&name.as_str()) {
                sources(&path, found);
            }
        } else if name.ends_with(".cinch") {
            found.push(path);
        }
    }
}

fn main() {
    for var in ["CINCH_PROJECT", "CINCH_STAGE", "CINCH_OPT", "CINCH_SHARED_CACHE", "CINCH_CLANG"] {
        println!("cargo:rerun-if-env-changed={var}");
    }
    let root = PathBuf::from(need("CARGO_MANIFEST_DIR"));
    let package = need("CARGO_PKG_NAME");
    let library = package.replace('-', "_");
    let prebuilt = root.join("prebuilt");
    let dir = if prebuilt.is_dir() { prebuilt_library(&prebuilt, &library) } else { build(&root, &package) };
    println!("cargo:rustc-link-search=native={}", dir.display());
    println!("cargo:rustc-link-lib=static={library}");
    // What the runtime calls in the C library; a Rust program links them anyway.
    for system in ["dl", "pthread", "m"] {
        println!("cargo:rustc-link-lib=dylib={system}");
    }
    println!("cargo:rustc-env=CINCH_EXPORTS={}", dir.join(format!("lib{library}.exports.json")).display());
}

/// The directory under `prebuilt` holding the library for the target cargo builds for.
fn prebuilt_library(prebuilt: &Path, library: &str) -> PathBuf {
    let target = need("TARGET");
    let dir = prebuilt.join(&target);
    println!("cargo:rerun-if-changed={}", dir.display());
    if !dir.join(format!("lib{library}.a")).is_file() {
        let mut held: Vec<String> =
            fs::read_dir(prebuilt).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        held.sort();
        panic!("this crate carries its Cinch library prebuilt for {} only, not for {target}", held.join(", "));
    }
    dir
}

/// The library built by cinch-project's `rust` route from `<package>.cinch` under `root`,
/// into `OUT_DIR`, which is returned.
fn build(root: &Path, package: &str) -> PathBuf {
    let entry = root.join(format!("{package}.cinch"));
    let out = PathBuf::from(need("OUT_DIR"));
    let mut found = vec![];
    sources(root, &mut found);
    for path in &found {
        println!("cargo:rerun-if-changed={}", path.display());
    }
    let opt = env::var("CINCH_OPT").unwrap_or_else(|_| "2".into());
    let status = Command::new(need("CINCH_PROJECT"))
        .args(["--stage", &need("CINCH_STAGE"), "--opt", &opt, "--route", "rust", "--root"])
        .arg(root)
        .arg("--out")
        .arg(&out)
        .arg(&entry)
        .status()
        .unwrap_or_else(|e| panic!("run cinch-project: {e}"));
    assert!(status.success(), "cinch-project could not build {}", entry.display());
    out
}
