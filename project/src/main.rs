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
//!                   [--clang-flag ARG]... [--keep] [--no-lto] [--no-scalar-imports]
//!                   [--lib shared|static] [--route crates|pypi|all [--crates DIR]]
//!                   ENTRY [--run [-- ARGS...]]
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
//! `--route crates|pypi|all` makes the program's foreign imports of Rust functions and Python
//! functions callable, through a bridge built from the crates manifest `--crates DIR` names
//! (`route.rs`; project/README.md, "Routes"). Without it the build is unchanged.
//!
//! `--lib shared` builds `OUT/lib<stem>.so` instead of an executable, `--lib static`
//! `OUT/lib<stem>.a` (the stem's hyphens become underscores), from an entry with
//! `foreign export ccall` declarations and no `main`: the caller supplies `main`. Every
//! object is position-independent; the library's only global symbols are its exports,
//! so the runtime's Rust symbols (its allocator among them) never meet a Rust caller's;
//! and a constructor tells the runtime the program counts references, as a generated
//! `main` does. project/README.md, "Library mode", gives the rule a caller keeps.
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
mod route;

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
    lib: Option<Lib>,
    routes: route::Routes,
    crates: Option<PathBuf>,
    program_args: Vec<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Lib {
    Shared,
    Static,
}

fn usage() -> ! {
    eprintln!("usage: cinch-project --stage DIR --root DIR --out DIR [--opt N] [--jobs N] [--link ARG]... [--clang-flag ARG]... [--keep] [--no-lto] [--no-scalar-imports] [--lib shared|static] [--route crates|pypi|all [--crates DIR]] ENTRY [--run [-- ARGS...]]");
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
    let mut lib = None;
    let (mut routes, mut crates) = (route::Routes::default(), None);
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
            "--lib" => {
                lib = Some(match value().as_str() {
                    "shared" => Lib::Shared,
                    "static" => Lib::Static,
                    _ => usage(),
                })
            }
            "--route" => routes.add(&value()).unwrap_or_else(|e| {
                eprintln!("cinch-project: {e}");
                usage()
            }),
            "--crates" => crates = Some(PathBuf::from(value())),
            "--" => program_args = words.by_ref().collect(),
            _ if w.starts_with('-') || entry.is_some() => usage(),
            _ => entry = Some(PathBuf::from(w)),
        }
    }
    match (stage, root, out, entry) {
        (Some(stage), Some(root), Some(out), Some(entry)) if !(run && lib.is_some()) => {
            Args { stage, root, out, entry, opt, jobs, run, link, clang_flag, keep, lto, scalar_imports, lib, routes, crates, program_args }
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
/// a file under `root` first, then under `extra` (the routes' module), else, when `base`
/// lacks the module, its source under `stdlib`.
/// An import found in neither is left to the base package, which reports it if missing.
fn project_files(
    root: &Path,
    extra: Option<&Path>,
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
            _ if extra.is_some_and(|e| e.join(&key).is_file()) => extra.unwrap_or(root).join(&key),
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
/// with the same build time and a binary 0.5% larger. An executable links `-no-pie`; a
/// library is position-independent (`--lib`), which the library object, free of absolute
/// 32-bit relocations, allows.
const LTO_COMPILE: &[&str] = &["-flto=thin"];
const LTO_LINK: &[&str] = &[
    "-flto=thin",
    "-fuse-ld=lld",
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
    let route_root = a.routes.any().then(route::cinch_root);
    let files = project_files(&root, route_root.as_deref(), &stdlib, &base_names, &entry)?;
    let files_sources: Vec<String> = files.values().map(|b| String::from_utf8_lossy(b).into_owned()).collect();
    let route_links = match a.routes.any() {
        true if a.lib.is_some() => return Err("--route builds a program, not a library (--lib)".into()),
        true => route::bridge(a.routes, a.crates.as_deref(), &files_sources, &out, entry_stem(&entry))?,
        false => vec![],
    };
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
            clang_flags: lto
                .iter()
                .flat_map(|_| LTO_COMPILE.iter().map(|f| f.to_string()))
                .chain(a.lib.map(|_| "-fPIC".to_owned()))
                .chain(a.clang_flag.iter().cloned())
                .collect(),
            output_bin: None,
            extra_roots: vec![],
            prebuilt_stage: None,
            compare_modules: None,
            compare_main_ir: None,
            target_triple: None,
            skip_link: a.lib.is_some(),
            link_flags: lto
                .iter()
                .flat_map(|level| LTO_LINK.iter().map(|f| f.to_string()).chain([format!("-O{level}")]))
                .chain(a.lib.is_none().then(|| "-no-pie".to_owned()))
                .chain(a.link.iter().cloned())
                .chain(route_links)
                .collect(),
        },
    )?;
    let exe = match a.lib {
        None => {
            let exe = out.join(stem);
            fs::copy(&pass.executable, &exe).map_err(|e| format!("copy executable: {e}"))?;
            exe
        }
        Some(kind) => link_library(a, kind, &out, &runtime, lto, stem, &exports(&files_sources))?,
    };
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

fn entry_stem(entry: &Path) -> &str {
    entry.file_stem().and_then(|s| s.to_str()).unwrap_or("main")
}

/// The C symbols the sources export: the quoted name of each `foreign export ccall` line.
fn exports(sources: &[String]) -> Vec<String> {
    let mut names: Vec<String> = sources
        .iter()
        .flat_map(|s| s.lines())
        .filter_map(|l| l.trim_start().strip_prefix("foreign export ccall \""))
        .filter_map(|rest| rest.split('"').next().map(str::to_owned))
        .collect();
    names.sort();
    names.dedup();
    names
}

/// The constructor every library carries (`library-init.c`), compiled once per build.
const LIBRARY_INIT: &str = include_str!("library-init.c");

fn run(argv: &[String], what: &str) -> Result<(), String> {
    let out = Command::new(&argv[0]).args(&argv[1..]).output().map_err(|e| format!("{what}: {}: {e}", argv[0]))?;
    if out.status.success() {
        return Ok(());
    }
    let log = String::from_utf8_lossy(&out.stderr);
    let tail: String = log.chars().rev().take(3000).collect::<Vec<_>>().into_iter().rev().collect();
    Err(format!("{what} failed:\n{tail}"))
}

/// Link the pass's objects (`pass/link-objects.json`), the library object, the runtime
/// archive and the constructor into `OUT/lib<stem>.so` or `.a`, its exports its only
/// global symbols: both are one relocatable object with every other symbol made local, so a
/// Rust caller's own allocator and std never meet the runtime's. `--link` arguments go to a
/// shared library's link; a static library's caller links what it needs.
fn link_library(a: &Args, kind: Lib, out: &Path, runtime: &Path, lto: Option<usize>, stem: &str, exports: &[String]) -> Result<PathBuf, String> {
    if exports.is_empty() {
        return Err("--lib: the entry and its modules declare no `foreign export ccall`".into());
    }
    let clang = env::var("CINCH_CLANG").unwrap_or_else(|_| "clang".into());
    let pass = out.join("pass");
    let path = pass.join("link-objects.json");
    let text = fs::read_to_string(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let doc = json::parse(&text).map_err(|e| format!("{}: {}", path.display(), e.0))?;
    let doc = doc.as_object().ok_or_else(|| format!("{}: not an object", path.display()))?;
    let base_object = doc.get("base_object").and_then(|v| v.as_str()).ok_or("link-objects.json: no base_object")?;
    let mut objects: Vec<String> = doc
        .get("objects")
        .and_then(|v| v.as_array())
        .ok_or("link-objects.json: no objects")?
        .iter()
        .filter_map(|v| v.as_str())
        .map(|o| pass.join(o).to_string_lossy().into_owned())
        .collect();
    let lib_dir = out.join("lib");
    fs::create_dir_all(&lib_dir).map_err(|e| format!("create {}: {e}", lib_dir.display()))?;
    let init_c = lib_dir.join("library-init.c");
    let init_o = lib_dir.join("library-init.o");
    fs::write(&init_c, LIBRARY_INIT).map_err(|e| format!("write {}: {e}", init_c.display()))?;
    let s = |p: &Path| p.to_string_lossy().into_owned();
    run(&[clang.clone(), "-c".into(), "-fPIC".into(), "-O2".into(), s(&init_c), "-o".into(), s(&init_o)], "compile library-init.c")?;
    objects.push(s(&init_o));
    objects.push(base_object.to_owned());
    let name = format!("lib{}", stem.replace('-', "_"));
    let started = Instant::now();
    // One relocatable object first, ld.lld -r running ThinLTO over bitcode inputs and
    // taking the runtime archive's members as the objects need them; then every symbol
    // but the exports made local. Stage 3's symbol names carry `@` (`data/list.map@RO`),
    // which an ELF linker reads as a symbol version, so a global one cannot reach a
    // shared library's link: localizing first is what lets it link at all.
    let merged = lib_dir.join(format!("{name}.o"));
    let mut argv = vec!["ld.lld".to_owned(), "-r".into()];
    if let Some(level) = lto {
        // Bitcode compiled from IR carries no PIC level, and lld -r otherwise takes the
        // relocation model from it, so ThinLTO is told the model outright.
        argv.extend(["-mllvm".into(), "-import-instr-limit=2000".into(), "-mllvm".into(), "-inline-threshold=2000".into()]);
        argv.extend(["-mllvm".into(), "-relocation-model=pic".into()]);
        argv.push(format!("--lto-O{level}"));
    }
    argv.extend(objects);
    argv.extend([s(runtime), "-o".into(), s(&merged)]);
    run(&argv, "merge the library's objects")?;
    let keep = lib_dir.join("exports.txt");
    fs::write(&keep, exports.join("\n") + "\n").map_err(|e| format!("write {}: {e}", keep.display()))?;
    run(&["llvm-objcopy".into(), format!("--keep-global-symbols={}", s(&keep)), s(&merged)], "localize the library's symbols")?;
    let lib = match kind {
        Lib::Shared => {
            let lib = out.join(format!("{name}.so"));
            // Stage 3 puts an absolute pointer in each closure entry's prefix data, inside
            // .text (`prefix <{ i64, i64 }> <{ tag, ptrtoint @tapp }>`), which no PIC flag
            // makes relative: the library is linked with text relocations (`-z notext`).
            let mut argv = vec![clang, "-shared".into(), "-fuse-ld=lld".into(), "-Wl,--gc-sections".into(), "-Wl,-z,notext".into()];
            argv.extend([s(&merged), "-o".into(), s(&lib)]);
            argv.extend(["-ldl".into(), "-lpthread".into(), "-lm".into()]);
            argv.extend(a.link.iter().cloned());
            run(&argv, "link the shared library")?;
            lib
        }
        Lib::Static => {
            let lib = out.join(format!("{name}.a"));
            let _ = fs::remove_file(&lib);
            run(&["llvm-ar".into(), "rcs".into(), s(&lib), s(&merged)], "archive the static library")?;
            lib
        }
    };
    eprintln!("cinch-project: {name}: exports {} ({:.1} s to link)", exports.join(", "), started.elapsed().as_secs_f64());
    Ok(lib)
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
