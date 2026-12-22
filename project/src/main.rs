//! cinch-project: build a Cinch program of several modules with the self-hosted Stage 3
//! compiler, and optionally run it.
//!
//! Stage 3 compiles one module against one interfaces package; joining a program's modules
//! is done by upstream's `cinch-bootstrap` crate (`module_build::run_pass`), which upstream's
//! own tests call (`seed/tests/common/external_frontend/modules.rs`) but which ships no
//! command for a user's project. This is that call and nothing more: the program's modules
//! are the entry's imports found as files under the root, followed transitively, keyed by
//! their path as Cinch names modules, with the entry keyed `Main` as module_build expects.
//! A standard-library module the stage's base package does not hold (it holds what the
//! compiler itself imports) is compiled from the stage tree's `packages/stdlib` as part of
//! the program, as upstream's `stdlib_closure` does for the compiler's own build.
//! It goes when upstream ships a project build for Stage 3.
//!
//!     cinch-project --stage DIR --root DIR --out DIR [--opt N] [--jobs N] [--link ARG]...
//!                   [--clang-flag ARG]... [--keep] [--no-lto] [--no-scalar-imports] ENTRY
//!                   [--run [-- ARGS...]]
//!
//! `--stage` is a bootstrap stage directory (`build/bootstrap/stage3`): its `cinch`, its
//! `base.cpk`, and the library object and runtime archive its `base-objects.json` names.
//! The executable is written to `OUT/<entry stem>`; with `--run` it is run from the current
//! directory and this exits with its status. Each `--link` argument is handed to the link
//! as it is, after the program's objects: a static library a foreign import needs, as the
//! seed's `--native-object` takes one. Each `--clang-flag` is handed to clang when it
//! compiles a module's IR to an object (`-flto=thin`, say, with the link flags ThinLTO needs).
//! `--keep` leaves each module's work, its LLVM IR (`unit.ll`) among it, under `OUT/pass`.
//!
//! Built with the `scalar-imports` feature, a build at `--opt` 1 or more gives LLVM the
//! standard library's scalar implementations (a primitive such as `wrapping-add-i64`, a
//! wrapper of one) at each call site, so they inline into the program as they would into
//! one module; the library object still provides every symbol. `--no-scalar-imports` calls
//! them in the object instead, to measure the difference.
//!
//! At `--opt` 2 or more the program's modules are compiled to ThinLTO bitcode and linked by
//! lld with LLVM's cross-module import and inline limits raised to 2000 (`LTO_COMPILE`,
//! `LTO_LINK`), so a small function one module exports inlines into its callers as it would
//! inside one module. Stage 3 compiles a module at a time and otherwise leaves every call
//! between a program's modules out of line. `--no-lto` links plain objects, to measure.
use cinch_bootstrap::{
    bootstrap::{self, BootstrapContext},
    json,
    module_build::{self, Base, PassOptions},
    pack_interfaces::PackedInterfaces,
    shard_ir::ObjectCache,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::{Path, PathBuf},
    process::{self, Command},
    sync::Arc,
    time::Instant,
};

struct Args {
    stage: PathBuf,
    root: PathBuf,
    out: PathBuf,
    entry: PathBuf,
    opt: usize,
    jobs: usize,
    run: bool,
    link: Vec<String>,
    clang_flag: Vec<String>,
    keep: bool,
    lto: bool,
    #[cfg_attr(not(feature = "scalar-imports"), allow(dead_code))]
    scalar_imports: bool,
    program_args: Vec<String>,
}

fn usage() -> ! {
    eprintln!("usage: cinch-project --stage DIR --root DIR --out DIR [--opt N] [--jobs N] [--link ARG]... [--clang-flag ARG]... [--keep] [--no-lto] [--no-scalar-imports] ENTRY [--run [-- ARGS...]]");
    process::exit(2)
}

fn parse_args() -> Args {
    let mut words = env::args().skip(1);
    let (mut stage, mut root, mut out, mut entry) = (None, None, None, None);
    let (mut opt, mut jobs, mut run, mut link, mut program_args) = (2, 3, false, vec![], vec![]);
    let mut clang_flag = vec![];
    let mut keep = false;
    let mut lto = true;
    let mut scalar_imports = true;
    while let Some(w) = words.next() {
        let mut value = || words.next().unwrap_or_else(|| usage());
        match w.as_str() {
            "--stage" => stage = Some(PathBuf::from(value())),
            "--root" => root = Some(PathBuf::from(value())),
            "--out" => out = Some(PathBuf::from(value())),
            "--opt" => opt = value().parse().unwrap_or_else(|_| usage()),
            "--jobs" => jobs = value().parse().unwrap_or_else(|_| usage()),
            "--run" => run = true,
            "--link" => link.push(value()),
            "--clang-flag" => clang_flag.push(value()),
            "--keep" => keep = true,
            "--no-lto" => lto = false,
            "--no-scalar-imports" => scalar_imports = false,
            "--" => program_args = words.by_ref().collect(),
            _ if w.starts_with('-') || entry.is_some() => usage(),
            _ => entry = Some(PathBuf::from(w)),
        }
    }
    match (stage, root, out, entry) {
        (Some(stage), Some(root), Some(out), Some(entry)) => {
            Args { stage, root, out, entry, opt, jobs, run, link, clang_flag, keep, lto, scalar_imports, program_args }
        }
        _ => usage(),
    }
}

/// The modules a source imports, by name: the second word of each line whose first word is
/// `import`, as module_build reads them.
fn imports(source: &str) -> Vec<String> {
    source
        .lines()
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            (w.next() == Some("import")).then(|| w.next()).flatten().map(str::to_owned)
        })
        .collect()
}

/// The modules the base package holds interfaces for.
fn base_modules(cpk: &Path) -> Result<BTreeSet<String>, String> {
    let bytes = fs::read(cpk).map_err(|e| format!("read {}: {e}", cpk.display()))?;
    Ok(PackedInterfaces::parse(&bytes)?.documents()?.into_iter().map(|d| d.0).collect())
}

/// The entry and every module it reaches, keyed `<module>.cinch`, the entry as `Main.cinch`:
/// a file under `root` first, else, when `base` lacks the module, its source under `stdlib`.
/// An import found in neither is left to the base package, which reports it if missing.
fn project_files(
    root: &Path,
    stdlib: &Path,
    base: &BTreeSet<String>,
    entry: &Path,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let read = |p: &Path| fs::read(p).map_err(|e| format!("read {}: {e}", p.display()));
    let main = read(entry)?;
    let mut pending = imports(&String::from_utf8_lossy(&main));
    let mut files = BTreeMap::from([("Main.cinch".to_owned(), main)]);
    while let Some(name) = pending.pop() {
        let key = format!("{name}.cinch");
        let path = match (root.join(&key), stdlib.join(&key)) {
            _ if files.contains_key(&key) => continue,
            (own, _) if own.is_file() => own,
            (_, library) if !base.contains(&name) && library.is_file() => library,
            _ => continue,
        };
        let body = read(&path)?;
        pending.extend(imports(&String::from_utf8_lossy(&body)));
        files.insert(key, body);
    }
    Ok(files)
}

/// The library object and runtime archive the stage's `base-objects.json` names, and its target.
fn base_inputs(stage: &Path) -> Result<(String, PathBuf, PathBuf), String> {
    let path = stage.join("base-objects.json");
    let text = fs::read_to_string(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let doc = json::parse(&text).map_err(|e| format!("{}: {}", path.display(), e.0))?;
    let field = |k: &str| {
        doc.as_object().and_then(|o| o.get(k)).and_then(|v| v.as_str()).map(str::to_owned)
            .ok_or_else(|| format!("{}: no {k}", path.display()))
    };
    Ok((field("target")?, field("object")?.into(), field("runtime_archive")?.into()))
}

/// Clang flags and link flags for a ThinLTO build. LLVM's default limits (an import of 100
/// instructions, an inline threshold of 225) leave a reader's bounds-checked load, cold paths
/// and all, as a call; at 2000 cinch-flatbuffers' reader bench runs in 0.06 s against 0.13 s,
/// with the same build time and a binary 0.5% larger. The library object is not
/// position-independent, so the program links `-no-pie`.
const LTO_COMPILE: &[&str] = &["-flto=thin"];
const LTO_LINK: &[&str] = &[
    "-flto=thin",
    "-fuse-ld=lld",
    "-no-pie",
    "-Wl,-mllvm,-import-instr-limit=2000",
    "-Wl,-mllvm,-inline-threshold=2000",
];

fn build(a: &Args) -> Result<PathBuf, String> {
    let abs = |p: &Path| p.canonicalize().map_err(|e| format!("{}: {e}", p.display()));
    let (stage, root, entry) = (abs(&a.stage)?, abs(&a.root)?, abs(&a.entry)?);
    fs::create_dir_all(&a.out).map_err(|e| format!("create {}: {e}", a.out.display()))?;
    let out = abs(&a.out)?;
    let clang = env::var("CINCH_CLANG").unwrap_or_else(|_| "clang".into());
    let (target, object, runtime) = base_inputs(&stage)?;
    let base = Base::from_files(&target, &stage.join("base.cpk"), &object, &runtime, &out.join("base"), &clang)?;
    #[cfg(feature = "scalar-imports")]
    let base = if a.opt > 0 && a.scalar_imports { base.import_scalars(&clang)? } else { base };
    let base_names = base_modules(&stage.join("base.cpk"))?;
    let stdlib = stage.join("../../../packages/stdlib");
    let files = project_files(&root, &stdlib, &base_names, &entry)?;
    let modules = files.len();
    let graph = module_build::module_graph(files)?;
    let shared = bootstrap::resolve_shared_cache();
    let cache = ObjectCache::new(shared.as_deref().unwrap_or(&out).join("shard-cache"), &clang)?;
    let stem = entry.file_stem().and_then(|s| s.to_str()).unwrap_or("main");
    let lto = (a.lto && a.opt >= 2).then(|| a.opt.min(3));
    let started = Instant::now();
    let pass = module_build::run_pass(
        &BootstrapContext::from_env(),
        &stage.join("cinch"),
        &out.join("pass"),
        &bootstrap::environment()?,
        &base,
        &graph,
        Arc::new(cache),
        shared.as_deref(),
        &PassOptions {
            jobs: a.jobs,
            opt: a.opt,
            keep: a.keep,
            publish_interfaces: false,
            clang,
            clang_flags: lto.iter().flat_map(|_| LTO_COMPILE.iter().map(|f| f.to_string())).chain(a.clang_flag.iter().cloned()).collect(),
            output_bin: None,
            extra_roots: vec![],
            prebuilt_stage: None,
            compare_modules: None,
            compare_main_ir: None,
            target_triple: None,
            skip_link: false,
            link_flags: lto
                .iter()
                .flat_map(|level| LTO_LINK.iter().map(|f| f.to_string()).chain([format!("-O{level}")]))
                .chain(a.link.iter().cloned())
                .collect(),
        },
    )?;
    let exe = out.join(stem);
    fs::copy(&pass.executable, &exe).map_err(|e| format!("copy executable: {e}"))?;
    eprintln!(
        "cinch-project: {stem}: {modules} modules ({} base), {} compiled, {} reused, {:.1} s -> {}",
        base_names.len(),
        pass.compiled,
        pass.reused + pass.shared_reused,
        started.elapsed().as_secs_f64(),
        exe.display()
    );
    Ok(exe)
}

fn main() {
    let a = parse_args();
    let exe = build(&a).unwrap_or_else(|e| {
        // module_build names the entry `Main.cinch`; a diagnostic points at its real file.
        let e = e.replace("(in Main.cinch:", &format!("(in {}:", a.entry.display()));
        eprintln!("cinch-project: {e}");
        process::exit(1)
    });
    if a.run {
        let status = Command::new(&exe).args(&a.program_args).status().unwrap_or_else(|e| {
            eprintln!("cinch-project: run {}: {e}", exe.display());
            process::exit(1)
        });
        process::exit(status.code().unwrap_or(128));
    }
}
