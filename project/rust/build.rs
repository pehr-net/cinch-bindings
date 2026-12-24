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
//!
//! The library a distribution installed (a Debian `-dev` package, a Nix derivation: the layout
//! `cinch-project --make-prefix` writes) is linked instead when `CINCH_SYSTEM_LIBRARY` is `1`,
//! or when the crate carries nothing prebuilt and `CINCH_PROJECT` is unset, as in a
//! distribution's source package of the crate. pkg-config names its directory, under the
//! package's name, and the exports manifest is beside the shared library there. The script
//! asks the pkg-config program for that one variable rather than depending on the pkg-config
//! crate: an optional dependency still enters every user's lockfile, and offline resolution
//! with it.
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
    for var in ["CINCH_PROJECT", "CINCH_STAGE", "CINCH_OPT", "CINCH_SHARED_CACHE", "CINCH_CLANG", "CINCH_SYSTEM_LIBRARY", "PKG_CONFIG_PATH"] {
        println!("cargo:rerun-if-env-changed={var}");
    }
    let root = PathBuf::from(need("CARGO_MANIFEST_DIR"));
    let package = need("CARGO_PKG_NAME");
    let library = package.replace('-', "_");
    let prebuilt = root.join("prebuilt");
    let system = env::var("CINCH_SYSTEM_LIBRARY").as_deref() == Ok("1")
        || (!prebuilt.is_dir() && env::var_os("CINCH_PROJECT").is_none());
    if system {
        let dir = system_library(&package, &library);
        println!("cargo:rustc-link-search=native={}", dir.display());
        println!("cargo:rustc-link-lib=dylib={library}");
        println!("cargo:rustc-env=CINCH_EXPORTS={}", dir.join(format!("lib{library}.exports.json")).display());
        return;
    }
    let dir = if prebuilt.is_dir() { prebuilt_library(&prebuilt, &library) } else { build(&root, &package) };
    println!("cargo:rustc-link-search=native={}", dir.display());
    println!("cargo:rustc-link-lib=static={library}");
    // What the runtime calls in the C library; a Rust program links them anyway.
    for system in ["dl", "pthread", "m"] {
        println!("cargo:rustc-link-lib=dylib={system}");
    }
    println!("cargo:rustc-env=CINCH_EXPORTS={}", dir.join(format!("lib{library}.exports.json")).display());
}

/// The library directory pkg-config gives for `package`, which must hold the shared library's
/// exports manifest.
fn system_library(package: &str, library: &str) -> PathBuf {
    let pkg_config = env::var("PKG_CONFIG").unwrap_or_else(|_| "pkg-config".into());
    let out = Command::new(&pkg_config).args(["--variable=libdir", package]).output().unwrap_or_else(|e| {
        panic!("{pkg_config}: {e}: a Cinch library's crate with nothing prebuilt and no CINCH_PROJECT links the installed library, which pkg-config finds")
    });
    let dir = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    if !out.status.success() || dir.as_os_str().is_empty() {
        panic!("pkg-config does not know {package} (PKG_CONFIG_PATH names where its .pc is): install the library's -dev package, or set CINCH_PROJECT and CINCH_STAGE to build it");
    }
    let manifest = dir.join(format!("lib{library}.exports.json"));
    assert!(manifest.is_file(), "pkg-config puts {package} in {}, which holds no {}", dir.display(), manifest.display());
    dir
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
