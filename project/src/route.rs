//! The `crates` and `pypi` routes: a program calling a Rust function from a crate, or a
//! Python function from a package, by its foreign import declarations alone.
//!
//!     cinch-project ... --route crates|pypi|imports|all [--crates DIR] ENTRY
//!
//! A foreign import whose symbol is a Rust path (`"memchr::memmem::find"`) is a `crates`
//! import; one whose symbol starts `py:` (`"py:pyarrow.compute.sum"`) is a `pypi` import.
//! With `--route crates` or `pypi`, this reads every such declaration in the program's modules (one line
//! each), and builds the program's bridge: the crate whose manifest is in DIR (default:
//! the route's own, `route/default`, which holds no crates but Python), its library rooted
//! at `route/bridge.rs`, with the imports handed to its build as data
//! (`CINCH_ROUTE_IMPORTS`). Each import becomes one instantiation of a fixed macro in
//! `route/src/lib.rs`; nothing is written as source. The bridge is a static library, linked
//! into the program as one object whose only global symbols are the ones the program
//! imports (`bridge`), and the route's Cinch module (`route/held`, from `route/cinch`)
//! joins the program's sources. A library (`--lib`, the export routes) takes the bridge into
//! its merged object the same way. Without an import route, or with no import declared,
//! none of this runs.
//! project/README.md, "Calling Rust and Python", says what a program writes.
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    time::Instant,
};

#[derive(Clone, Copy, Default)]
pub struct Routes {
    pub crates: bool,
    pub pypi: bool,
}

impl Routes {
    pub fn any(self) -> bool {
        self.crates || self.pypi
    }

    /// Add the import routes a word names: `crates`, `pypi`, or a comma-separated list of them.
    pub fn add(&mut self, value: &str) -> Result<(), String> {
        for word in value.split(',') {
            match word {
                "crates" => self.crates = true,
                "pypi" => self.pypi = true,
                _ => return Err(format!("--route: no route {word:?} (rust, python, exports, crates, pypi, imports, all)")),
            }
        }
        Ok(())
    }
}

/// The directory holding the route's own sources: this crate's `route/`.
fn home() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("route")
}

/// Where the route's Cinch module is found: a source root beside the program's.
pub fn cinch_root() -> PathBuf {
    home().join("cinch")
}

/// Refuse a run whose root ships a cinch-bindings `project/route/` that differs from the one
/// this driver reads. The driver reads its route sources from where it was built, while a
/// crates manifest under the root (`../../project/route/bridge.rs`) reads the root's, so a
/// driver built from another cinch-bindings would join two versions of one route in one
/// program. A root without `project/route/`, or whose `project/route/` is the driver's own,
/// passes.
pub fn check_current(root: &Path) -> Result<(), String> {
    let shipped = root.join("project/route");
    match differs(&home(), &shipped) {
        None => Ok(()),
        Some(file) => Err(format!(
            "--route: this driver reads its route sources from {}, and the run's project/route at {} \
             differs from them ({file}): the driver was built from another cinch-bindings. \
             Rebuild cinch-project from this run's project/.",
            home().display(),
            shipped.display()
        )),
    }
}

/// The first file, by path relative to both, that one tree holds and the other lacks or holds
/// with other bytes; None when `shipped` is no directory or is `own` itself. A directory named
/// `target` is a build's output, not a source, and is skipped.
fn differs(own: &Path, shipped: &Path) -> Option<String> {
    let (Ok(a), Ok(b)) = (own.canonicalize(), shipped.canonicalize()) else { return None };
    if a == b || !b.is_dir() {
        return None;
    }
    let (left, right) = (tree(&a), tree(&b));
    let mut names: Vec<&PathBuf> = left.keys().chain(right.keys()).collect();
    names.sort();
    names.dedup();
    names.into_iter().find(|n| left.get(*n) != right.get(*n)).map(|n| n.display().to_string())
}

/// Every file under `dir`, keyed by its path relative to `dir`, with its bytes.
fn tree(dir: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    let mut files = std::collections::BTreeMap::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(d) = pending.pop() {
        let Ok(entries) = fs::read_dir(&d) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if entry.file_name() != "target" {
                    pending.push(path);
                }
            } else if let (Ok(rel), Ok(bytes)) = (path.strip_prefix(dir), fs::read(&path)) {
                files.insert(rel.to_path_buf(), bytes);
            }
        }
    }
    files
}

/// The Cinch types a route import may declare, as cinch-route's `c_type!` names them.
const SCALARS: &[&str] = &["I64", "U64", "I32", "U32", "I16", "U16", "I8", "U8", "Isize", "Usize", "F64", "F32"];

struct Import {
    route: &'static str,
    symbol: String,
    params: Vec<String>,
    result: String,
}

/// True when the sources declare a route import, or import `route/held` (which declares
/// the route's own): the bridge is built only then, so a library built for every route that
/// calls none links as it would without.
pub fn declared(routes: Routes, sources: &[String]) -> bool {
    declared_symbols(sources).iter().any(|s| {
        s.starts_with("cinch_route::")
            || (routes.pypi && s.starts_with("py:"))
            || (routes.crates && s.contains("::"))
    })
}

/// The route imports the sources declare, for the routes asked for, each once.
fn imports(routes: Routes, sources: &[String]) -> Result<Vec<Import>, String> {
    let mut found: Vec<Import> = vec![];
    for line in sources.iter().flat_map(|s| s.lines()) {
        let Some(rest) = line.trim_start().strip_prefix("foreign import ccall \"") else { continue };
        let Some((symbol, declaration)) = rest.split_once('"') else { continue };
        let route = if symbol.starts_with("py:") {
            "python"
        } else if symbol.contains("::") && !symbol.starts_with("cinch_route::") {
            "rust"
        } else {
            continue;
        };
        if (route == "rust" && !routes.crates) || (route == "python" && !routes.pypi) {
            continue;
        }
        let (params, result) = signature(symbol, declaration)?;
        if route == "python" && (result == "Buffer" || params.iter().any(|p| p == "Buffer")) {
            return Err(format!("the route import {symbol:?}: a Buffer is lent to Rust only; Python takes bytes as Held"));
        }
        let import = Import { route, symbol: symbol.to_owned(), params, result };
        match found.iter().find(|i| i.symbol == import.symbol) {
            Some(i) if i.params == import.params && i.result == import.result => {}
            Some(_) => return Err(format!("the route import {symbol:?} is declared twice with different types")),
            None => found.push(import),
        }
    }
    Ok(found)
}

/// A declaration's parameter types and result type: ` name: P -> P -> [effects] R`.
fn signature(symbol: &str, declaration: &str) -> Result<(Vec<String>, String), String> {
    let wrong = |what: &str| {
        format!(
            "the route import {symbol:?}: {what}; a route import is declared on one line, its parameters among {} or Held, Given or Buffer, \
             its effects in [...], its result one of those or Unit",
            SCALARS.join(", ")
        )
    };
    let (_, ty) = declaration.split_once(':').ok_or_else(|| wrong("no type"))?;
    let ty = ty.split("--").next().unwrap_or(ty);
    let mut parts: Vec<&str> = ty.split("->").map(str::trim).collect();
    let last = parts.pop().ok_or_else(|| wrong("no type"))?;
    let (effects, result) = last.split_once(']').ok_or_else(|| wrong("no effect row before the result"))?;
    if !effects.trim_start().starts_with('[') {
        return Err(wrong("no effect row before the result"));
    }
    let result = result.trim();
    let known = |t: &str| SCALARS.contains(&t) || t == "Held" || t == "Given" || t == "Buffer";
    if !known(result) && result != "Unit" {
        return Err(wrong(&format!("the result {result} is not one the route converts")));
    }
    for p in &parts {
        if !known(p) {
            return Err(wrong(&format!("the parameter {p} is not one the route converts")));
        }
    }
    Ok((parts.into_iter().map(str::to_owned).collect(), result.to_owned()))
}

/// The library a manifest builds: `[lib] name`, else the package's name with `-` as `_`.
fn library_name(manifest: &Path) -> Result<String, String> {
    let text = fs::read_to_string(manifest).map_err(|e| format!("read {}: {e}", manifest.display()))?;
    let (mut section, mut package, mut lib) = (String::new(), None, None);
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line.to_owned();
        } else if let Some(value) = line.strip_prefix("name").map(str::trim_start).and_then(|v| v.strip_prefix('=')) {
            let value = value.trim().trim_matches('"').to_owned();
            match section.as_str() {
                "[package]" => package = Some(value.replace('-', "_")),
                "[lib]" => lib = Some(value),
                _ => {}
            }
        }
    }
    lib.or(package).ok_or_else(|| format!("{}: no package name", manifest.display()))
}

/// Every symbol the sources' foreign imports name: what the bridge keeps global.
fn declared_symbols(sources: &[String]) -> Vec<String> {
    let mut symbols: Vec<String> = sources
        .iter()
        .flat_map(|s| s.lines())
        .filter_map(|l| l.trim_start().strip_prefix("foreign import ccall \""))
        .filter_map(|rest| rest.split('"').next().map(str::to_owned))
        .collect();
    symbols.sort();
    symbols.dedup();
    symbols
}

fn run(command: &mut Command, what: &str) -> Result<(), String> {
    let out = command.output().map_err(|e| format!("{what}: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let log = String::from_utf8_lossy(&out.stderr);
    let tail: String = log.chars().rev().take(4000).collect::<Vec<_>>().into_iter().rev().collect();
    Err(format!("{what} failed:\n{tail}"))
}

/// Build the bridge for `sources` under `out/route` and return what the program's link
/// takes: the bridge as one object, and the native libraries it needs (libpython).
///
/// The crates manifest builds a static library. Its objects are merged into one
/// relocatable object (`ld.lld -r`, taking from the archive what the declared symbols
/// need), and every symbol but those the program's foreign imports name is made local
/// (`llvm-objcopy --keep-global-symbols`), as `--lib` does with the runtime: the bridge's
/// Rust standard library and allocator never meet the runtime's, and a symbol may hold any
/// character (`py:.sum`), which a shared library's export list could not.
pub fn bridge(routes: Routes, manifest: Option<&Path>, sources: &[String], out: &Path, stem: &str) -> Result<Vec<String>, String> {
    let imports = imports(routes, sources)?;
    let table: String = imports
        .iter()
        .map(|i| format!("{}\t{}\t{}\t{}\n", i.route, i.symbol, i.params.join(","), i.result))
        .collect();
    let manifest = match manifest {
        Some(dir) => dir.canonicalize().map_err(|e| format!("--crates {}: {e}", dir.display()))?,
        None => home().join("default"),
    }
    .join("Cargo.toml");
    // One cargo target directory for every program built into `out`; the rest per program.
    let target = out.join("route/target");
    let work = out.join("route").join(stem);
    fs::create_dir_all(&work).map_err(|e| format!("create {}: {e}", work.display()))?;
    let s = |p: &Path| p.to_string_lossy().into_owned();
    fs::write(work.join("imports.tsv"), &table).map_err(|e| format!("write imports.tsv: {e}"))?;
    let library = library_name(&manifest)?;
    // What the library links natively depends on the manifest alone, and rustc writes it
    // only when it builds, so it is kept beside the build.
    let native = target.join(format!("native-static-libs-{library}.txt"));
    let started = Instant::now();
    run(
        Command::new(env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
            .args(["rustc", "--release", "--frozen", "--offline", "--quiet", "--lib", "--manifest-path"])
            .arg(&manifest)
            .arg("--target-dir")
            .arg(&target)
            .arg("--")
            .arg(format!("--print=native-static-libs={}", s(&native)))
            .env("CINCH_ROUTE_IMPORTS", &table)
            .env("PYO3_PYTHON", env::var("PYO3_PYTHON").unwrap_or_else(|_| "python3".into())),
        &format!("the route bridge ({})", manifest.display()),
    )?;
    let archive = target.join("release").join(format!("lib{library}.a"));
    let symbols = declared_symbols(sources);
    let merged = work.join("bridge.o");
    let mut merge = Command::new("ld.lld");
    merge.arg("-r");
    for symbol in &symbols {
        merge.arg(format!("--undefined={symbol}"));
    }
    merge.arg(archive).arg("-o").arg(&merged);
    run(&mut merge, "merge the route bridge")?;
    let keep = work.join("keep.txt");
    fs::write(&keep, symbols.join("\n") + "\n").map_err(|e| format!("write {}: {e}", keep.display()))?;
    run(
        Command::new("llvm-objcopy").arg(format!("--keep-global-symbols={}", s(&keep))).arg(&merged),
        "localize the route bridge's symbols",
    )?;
    // Named by its content: the program's link is reused while its inputs' names are.
    let bytes = fs::read(&merged).map_err(|e| format!("read {}: {e}", merged.display()))?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash(&bytes, &mut hasher);
    let named = work.join(format!("bridge-{:016x}.o", std::hash::Hasher::finish(&hasher)));
    fs::rename(&merged, &named).map_err(|e| format!("rename {}: {e}", merged.display()))?;
    for old in fs::read_dir(&work).map_err(|e| format!("read {}: {e}", work.display()))?.flatten() {
        let name = old.file_name().to_string_lossy().into_owned();
        if name.starts_with("bridge-") && old.path() != named {
            let _ = fs::remove_file(old.path());
        }
    }
    let merged = named;
    let libs = fs::read_to_string(&native).map_err(|e| format!("read {}: {e}", native.display()))?;
    let libs = libs.split_whitespace().filter(|w| w.starts_with("-l")).map(str::to_owned);
    eprintln!(
        "cinch-project: route bridge: {} imports ({} rust, {} python), {:.1} s -> {}",
        imports.len(),
        imports.iter().filter(|i| i.route == "rust").count(),
        imports.iter().filter(|i| i.route == "python").count(),
        started.elapsed().as_secs_f64(),
        merged.display()
    );
    Ok([s(&merged)].into_iter().chain(libs).collect())
}

#[cfg(test)]
mod tests {
    use super::differs;
    use std::{fs, path::PathBuf};

    /// A fresh directory under the system's temporary directory, named for the test.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cinch-route-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("cinch/route")).unwrap();
        dir
    }

    #[test]
    fn the_same_tree_and_a_missing_one_pass() {
        let own = scratch("same");
        fs::write(own.join("cinch/route/held.cinch"), "module route/held\n").unwrap();
        assert_eq!(differs(&own, &own), None);
        assert_eq!(differs(&own, &own.join("absent")), None);
        fs::remove_dir_all(own).unwrap();
    }

    #[test]
    fn an_equal_copy_passes_and_its_build_output_is_ignored() {
        let (own, shipped) = (scratch("own-eq"), scratch("ship-eq"));
        for d in [&own, &shipped] {
            fs::write(d.join("cinch/route/held.cinch"), "module route/held\n").unwrap();
        }
        fs::create_dir_all(shipped.join("default/target")).unwrap();
        fs::write(shipped.join("default/target/x"), "built").unwrap();
        assert_eq!(differs(&own, &shipped), None);
        fs::remove_dir_all(own).unwrap();
        fs::remove_dir_all(shipped).unwrap();
    }

    #[test]
    fn a_changed_or_added_file_is_named() {
        let (own, shipped) = (scratch("own-ne"), scratch("ship-ne"));
        fs::write(own.join("cinch/route/held.cinch"), "old\n").unwrap();
        fs::write(shipped.join("cinch/route/held.cinch"), "new\n").unwrap();
        assert_eq!(differs(&own, &shipped).as_deref(), Some("cinch/route/held.cinch"));
        fs::write(shipped.join("cinch/route/held.cinch"), "old\n").unwrap();
        fs::write(shipped.join("bridge.rs"), "").unwrap();
        assert_eq!(differs(&own, &shipped).as_deref(), Some("bridge.rs"));
        fs::remove_dir_all(own).unwrap();
        fs::remove_dir_all(shipped).unwrap();
    }
}
