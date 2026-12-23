//! cinch-describe: the page for a Python or Rust package, as a Cinch program calls it.
//!
//!     cinch-describe pypi:NAME[@VERSION] [--from DIR] [--out DIR]
//!     cinch-describe crates:NAME[@VERSION] --from FILE [--out DIR]
//!
//! Writes `OUT/<registry>-<name>-<version>.md`, the page: every public function and type of
//! the package, its documentation as its authors wrote it, and the Cinch declaration that
//! calls it through the `pypi` or `crates` route, each parameter or result type the routes do
//! not carry yet marked as such. Beside it goes `.json`, the same description as data. Both
//! are output, rebuilt by the next run and never kept as code: the declarations stay a
//! program's to write (project/README.md, "Describing a package").
//!
//! For `pypi`, the package is imported by `python/describe.py` (`CINCH_PYTHON`, `python3`
//! unless set), from `--from DIR` first when given (a wheel unpacked there), else as the host
//! has it. Importing runs the package's code, so this runs on the VM, in the build sandbox.
//! For `crates`, `--from` names docs.rs's rustdoc JSON for the crate, zstd-compressed or not.
//! Nothing here reaches a network: `python/fetch.py` fetches both, in the fetch sandbox.
//!
//! The crate is its own, not the driver's, since it needs no Cinch compiler; `cinch-project
//! describe ...` runs it.
mod model;
mod page;
mod python;
mod rust;

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{self, Command},
};

const DESCRIBE_PY: &str = include_str!("../python/describe.py");

fn usage() -> ! {
    eprintln!("usage: cinch-describe pypi:NAME[@VERSION] [--from DIR] [--out DIR]\n       cinch-describe crates:NAME[@VERSION] --from FILE [--out DIR]");
    process::exit(2)
}

struct Spec {
    registry: String,
    name: String,
    version: Option<String>,
}

fn spec(s: &str) -> Result<Spec, String> {
    let (registry, rest) = s.split_once(':').ok_or_else(|| format!("{s}: not pypi:NAME or crates:NAME"))?;
    if registry != "pypi" && registry != "crates" {
        return Err(format!("{s}: the registry is pypi or crates"));
    }
    let (name, version) = match rest.split_once('@') {
        Some((n, v)) => (n, Some(v.to_owned()).filter(|v| v != "latest")),
        None => (rest, None),
    };
    let ok = |w: &str| !w.is_empty() && w.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
    if !ok(name) || version.as_deref().is_some_and(|v| !ok(v)) {
        return Err(format!("{s}: a name or version holding other than letters, digits, '.', '_' and '-'"));
    }
    Ok(Spec { registry: registry.into(), name: name.into(), version })
}

fn main() {
    let mut words = env::args().skip(1);
    let (mut target, mut from, mut out) = (None, None, PathBuf::from("."));
    while let Some(w) = words.next() {
        match w.as_str() {
            "--from" => from = Some(PathBuf::from(words.next().unwrap_or_else(|| usage()))),
            "--out" => out = PathBuf::from(words.next().unwrap_or_else(|| usage())),
            "-h" | "--help" => usage(),
            _ if target.is_none() && !w.starts_with('-') => target = Some(w),
            _ => usage(),
        }
    }
    let Some(target) = target else { usage() };
    if let Err(e) = run(&target, from.as_deref(), &out) {
        eprintln!("cinch-describe: {e}");
        process::exit(1)
    }
}

fn run(target: &str, from: Option<&Path>, out: &Path) -> Result<(), String> {
    let s = spec(target)?;
    let (description, docs) = if s.registry == "crates" {
        let from = from.ok_or("crates: --from names the rustdoc JSON (python/fetch.py fetches it from docs.rs)")?;
        let bytes = fs::read(from).map_err(|e| format!("read {}: {e}", from.display()))?;
        let krate = rust::load(&bytes).map_err(|e| format!("{}: {e}", from.display()))?;
        (rust::describe(&krate, &s.name), page::Docs::Markdown)
    } else {
        (python::describe(import(&s, from, out)?), page::Docs::Text)
    };
    if let Some(v) = &s.version {
        if *v != description.version {
            return Err(format!("{target}: asked for {v}, and what was read is {}", description.version));
        }
    }
    let text = page::render(&description, target, docs);
    fs::create_dir_all(out).map_err(|e| format!("create {}: {e}", out.display()))?;
    let stem = format!("{}-{}-{}", s.registry, s.name, description.version);
    let md = out.join(format!("{stem}.md"));
    fs::write(&md, text).map_err(|e| format!("write {}: {e}", md.display()))?;
    let json = out.join(format!("{stem}.json"));
    let data = serde_json::to_string_pretty(&description).map_err(|e| e.to_string())?;
    fs::write(&json, data + "\n").map_err(|e| format!("write {}: {e}", json.display()))?;
    let calls: Vec<_> = description.sections.iter().flat_map(|x| &x.items).filter_map(|i| i.decl.as_ref()).collect();
    let ready = calls.iter().filter(|c| c.carried()).count();
    eprintln!("cinch-describe: {} ({} calls, {ready} with every type carried)", md.display(), calls.len());
    Ok(())
}

/// The package as `python/describe.py` reads it, importing it in a Python of its own.
fn import(s: &Spec, from: Option<&Path>, out: &Path) -> Result<python::Package, String> {
    let script = out.join(".describe.py");
    fs::create_dir_all(out).map_err(|e| format!("create {}: {e}", out.display()))?;
    fs::write(&script, DESCRIBE_PY).map_err(|e| format!("write {}: {e}", script.display()))?;
    let python = env::var("CINCH_PYTHON").unwrap_or_else(|_| "python3".into());
    let mut cmd = Command::new(&python);
    cmd.arg("-I").arg(&script).arg(&s.name).arg(s.version.as_deref().unwrap_or("-"));
    match from {
        Some(dir) => cmd.arg(dir),
        None => cmd.arg("-"),
    };
    let got = cmd.output().map_err(|e| format!("{python}: {e}"));
    let _ = fs::remove_file(&script);
    let got = got?;
    if !got.status.success() {
        return Err(format!("importing {} failed:\n{}", s.name, String::from_utf8_lossy(&got.stderr).trim_end()));
    }
    serde_json::from_slice(&got.stdout).map_err(|e| format!("describe.py's answer: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn specs() {
        let s = spec("crates:semver@1.0.28").unwrap();
        assert_eq!((s.registry.as_str(), s.name.as_str(), s.version.as_deref()), ("crates", "semver", Some("1.0.28")));
        assert!(spec("pypi:json").unwrap().version.is_none());
        assert!(spec("crates:base64@latest").unwrap().version.is_none());
        assert!(spec("npm:left-pad").is_err());
        assert!(spec("pypi:../x").is_err());
    }
}
