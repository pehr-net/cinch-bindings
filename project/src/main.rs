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
//!                   [--clang-flag ARG]... [--keep] [--no-lto] [--scalar-imports | --no-scalar-imports]
//!                   [--compile-only]
//!                   [--lib shared|static]... [--route ROUTE]... [--package-version V]
//!                   [--crates DIR] [--make-pypi DIR] [--make-cargo DIR] [--make-prefix DIR] [--prefix-libdir REL]
//!                   ENTRY [--run [-- ARGS...]]
//!     cinch-project describe pypi:NAME[@VERSION] | crates:NAME[@VERSION] [--from PATH] [--out DIR]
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
//! `--lib shared` builds `OUT/lib<stem>.so` instead of an executable, `--lib static`
//! `OUT/lib<stem>.a` (the stem's hyphens become underscores), from an entry with
//! `foreign export ccall` declarations and no `main`: the caller supplies `main`. Every
//! object is position-independent and the library has no text relocations; its only global
//! symbols are its exports, so the runtime's Rust symbols (its allocator among them) never
//! meet a Rust caller's; and a constructor tells the runtime the program counts references,
//! as a generated `main` does. Beside the library goes `OUT/lib<stem>.exports.json`, each
//! export's C signature and the arguments a caller passes, read from the program's own
//! declarations (exports.rs). project/README.md, "Library mode", gives the rule a caller keeps.
//!
//! `--route` builds for a language: `rust` the static library and manifest a crate's build
//! script links (project/rust/), `python` the shared library packed as a wheel,
//! `OUT/wheels/<stem>-<V>-py3-none-<platform>.whl` (`--package-version`, 0.0.0 unless
//! given), whose `__init__.py` is project/python/cinch_library.py; `exports` both.
//! project/README.md, "Routes", says what each gives a caller.
//!
//! `--make-pypi DIR` and `--make-cargo DIR` lay the library out as a package its ecosystem
//! accepts, from the same entry: DIR a PyPI project (pyproject.toml, the loader, the shared
//! library, and the wheel under DIR/dist) or a cargo workspace whose crate carries the static
//! library prebuilt, so its user needs no Cinch compiler. Their metadata is the root's
//! `package.toml` (Cinch's manifest, with a `[publish]` table); the layout is done by the
//! fixed script project/publish/publish.py. project/README.md, "Publishing to PyPI and
//! crates.io", says what each tree holds and what publishing it takes. `--make-prefix DIR`
//! lays both libraries out as an install prefix (`lib/`, `lib/pkgconfig/`, `share/doc/`), the
//! tree a distribution's package installs ("Distributions"); `--prefix-libdir REL` puts the
//! libraries under REL in place of `lib/`, as Debian's multiarch directory wants.
//!
//! `--route crates`, `pypi` or `imports` (both) makes the program's foreign imports of Rust
//! and Python functions callable, through a bridge built from the crates manifest
//! `--crates DIR` names (`route.rs`; project/README.md, "Calling Rust and Python"), linked
//! into the program or library. `all` is every route. Without a route the build is unchanged.
//!
//! `--scalar-imports` gives clang, in a build at `--opt` 1 or more, the standard library's scalar
//! implementations (a primitive such as `wrapping-add-i64`, a wrapper of one) at each call
//! site, so they inline into the program as they would into one module (`scalars.rs`). The
//! library object still provides every symbol. It is off unless asked for; the
//! `scalar-imports` feature turns it on, through the patched crate's own import, and
//! `--no-scalar-imports` turns that off.
//!
//! At `--opt` 2 or more the program's modules are compiled to ThinLTO bitcode and linked by
//! lld with LLVM's cross-module import and inline limits raised to 2000 (`LTO_COMPILE`,
//! `LTO_LINK`), so a small function one module exports inlines into its callers as it would
//! inside one module. Stage 3 compiles a module at a time and otherwise leaves every call
//! between a program's modules out of line. `--no-lto` links plain objects, to measure.
//!
//! Builds into one OUT at the same time do not meet: the first works in OUT, each other in a
//! directory of its own there, and a finished file takes its name by rename (`work.rs`;
//! project/README.md, "Builds side by side"). `--run` runs this build's own copy.
//!
//! `--compile-only` stops once every module is an object (with `--lib` or a `--route`, position-independent,
//! and with the exports read as a library's are): nothing is linked, packed or run.
mod describe;
mod exports;
mod route;
mod scalars;
mod work;

use cinch_bootstrap::{
    bootstrap::{self, BootstrapContext},
    json::{self, Json},
    module_build::{self, Base, PassOptions},
    pack_interfaces::PackedInterfaces,
    sha256,
    shard_ir::ObjectCache,
    sys::{flock_file, LOCK_EX},
};
use std::{
    collections::{BTreeMap, BTreeSet, hash_map::DefaultHasher},
    env, fs,
    hash::{Hash, Hasher},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{self, Command},
    sync::Arc,
    time::Instant,
};
use work::Work;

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
    scalar_imports: bool,
    compile_only: bool,
    libs: Vec<Lib>,
    wheel: bool,
    package_version: String,
    routes: route::Routes,
    crates: Option<PathBuf>,
    make_pypi: Option<PathBuf>,
    make_cargo: Option<PathBuf>,
    make_prefix: Option<PathBuf>,
    prefix_libdir: Option<String>,
    program_args: Vec<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Lib {
    Shared,
    Static,
}

fn usage() -> ! {
    eprintln!("usage: cinch-project --stage DIR --root DIR --out DIR [--opt N] [--jobs N] [--link ARG]... [--clang-flag ARG]... [--keep] [--no-lto] [--scalar-imports | --no-scalar-imports] [--compile-only] [--lib shared|static]... [--route rust|python|crates|pypi|exports|imports|all]... [--package-version V] [--crates DIR] [--make-pypi DIR] [--make-cargo DIR] [--make-prefix DIR] [--prefix-libdir REL] ENTRY [--run [-- ARGS...]]");
    process::exit(2)
}

fn parse_args() -> Args {
    let mut words = env::args().skip(1);
    let (mut stage, mut root, mut out, mut entry) = (None, None, None, None);
    let (mut opt, mut jobs, mut run, mut link, mut program_args) = (2, 3, false, vec![], vec![]);
    let mut clang_flag = vec![];
    let mut keep = false;
    let mut lto = true;
    let mut scalar_imports = cfg!(feature = "scalar-imports");
    let mut compile_only = false;
    let (mut libs, mut wheel, mut package_version) = (vec![], false, "0.0.0".to_owned());
    let (mut routes, mut crates) = (route::Routes::default(), None);
    let (mut make_pypi, mut make_cargo, mut make_prefix, mut prefix_libdir) = (None, None, None, None);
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
            "--scalar-imports" => scalar_imports = true,
            "--no-scalar-imports" => scalar_imports = false,
            "--compile-only" => compile_only = true,
            "--lib" => libs.push(match value().as_str() {
                "shared" => Lib::Shared,
                "static" => Lib::Static,
                _ => usage(),
            }),
            // The export routes make a library; the import routes a bridge (route.rs).
            "--route" => match value().as_str() {
                "rust" => libs.push(Lib::Static),
                "python" => {
                    libs.push(Lib::Shared);
                    wheel = true
                }
                w @ ("exports" | "all") => {
                    libs.extend([Lib::Static, Lib::Shared]);
                    wheel = true;
                    if w == "all" {
                        routes.add("crates,pypi").unwrap_or_else(|_| usage())
                    }
                }
                "imports" => routes.add("crates,pypi").unwrap_or_else(|_| usage()),
                w => routes.add(w).unwrap_or_else(|e| {
                    eprintln!("cinch-project: {e}");
                    usage()
                }),
            },
            "--crates" => crates = Some(PathBuf::from(value())),
            "--package-version" => package_version = value(),
            // A package for an ecosystem: the shared library for PyPI, the static for crates.io.
            "--make-pypi" => {
                make_pypi = Some(PathBuf::from(value()));
                libs.push(Lib::Shared)
            }
            "--make-cargo" => {
                make_cargo = Some(PathBuf::from(value()));
                libs.push(Lib::Static)
            }
            "--make-prefix" => {
                make_prefix = Some(PathBuf::from(value()));
                libs.extend([Lib::Shared, Lib::Static])
            }
            "--prefix-libdir" => prefix_libdir = Some(value()),
            "--" => program_args = words.by_ref().collect(),
            _ if w.starts_with('-') || entry.is_some() => usage(),
            _ => entry = Some(PathBuf::from(w)),
        }
    }
    libs.sort_by_key(|l| *l as u8);
    libs.dedup();
    match (stage, root, out, entry) {
        (Some(stage), Some(root), Some(out), Some(entry)) if !(run && (compile_only || !libs.is_empty())) => Args {
            stage, root, out, entry, opt, jobs, run, link, clang_flag, keep, lto, scalar_imports, compile_only, libs, wheel, package_version, routes,
            crates, make_pypi, make_cargo, make_prefix, prefix_libdir, program_args,
        },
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
fn base_inputs(stage: &Path) -> Result<(String, PathBuf, PathBuf, String), String> {
    let path = stage.join("base-objects.json");
    let text = fs::read_to_string(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let doc = json::parse(&text).map_err(|e| format!("{}: {}", path.display(), e.0))?;
    let field = |k: &str| {
        doc.as_object().and_then(|o| o.get(k)).and_then(|v| v.as_str()).map(str::to_owned)
            .ok_or_else(|| format!("{}: no {k}", path.display()))
    };
    Ok((field("target")?, field("object")?.into(), field("runtime_archive")?.into(), field("object_sha256")?))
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

/// Builds the entry. Returns the file to run or name, and the place it was built in, which holds
/// it until the caller is done.
fn build(a: &Args) -> Result<(PathBuf, Work), String> {
    let abs = |p: &Path| p.canonicalize().map_err(|e| format!("{}: {e}", p.display()));
    let (stage, root, entry) = (abs(&a.stage)?, abs(&a.root)?, abs(&a.entry)?);
    fs::create_dir_all(&a.out).map_err(|e| format!("create {}: {e}", a.out.display()))?;
    // What --keep and --compile-only are asked for is OUT/pass itself, so they wait for it.
    let work = Work::take(&abs(&a.out)?, a.keep || a.compile_only)?;
    let out = work.dir.clone();
    let clang = env::var("CINCH_CLANG").unwrap_or_else(|_| "clang".into());
    let (target, object, runtime, object_sha) = base_inputs(&stage)?;
    let base = Base::from_files(&target, &stage.join("base.cpk"), &object, &runtime, &out.join("base"), &clang)?;
    scalars::check_object(&object, &base.manifest)?;
    #[cfg(feature = "scalar-imports")]
    let base = if a.opt > 0 && a.scalar_imports { base.import_scalars(&clang)? } else { base };
    let shared = bootstrap::resolve_shared_cache();
    let scalar_flags = if cfg!(not(feature = "scalar-imports")) && a.opt > 0 && a.scalar_imports {
        scalars::flags(&object, &base.manifest, &target, &out, &shared.as_deref().unwrap_or(&out).join("scalars"), &clang)?
    } else {
        vec![]
    };
    let base_names = base_modules(&stage.join("base.cpk"))?;
    let stdlib = stage.join("../../../packages/stdlib");
    // The route's Cinch modules: an import route's `route/held`, a library's `route/lent`.
    let routed = a.routes.any() || !a.libs.is_empty();
    if routed {
        route::check_current(&root)?;
    }
    let route_root = routed.then(route::cinch_root);
    let files = project_files(&root, route_root.as_deref(), &stdlib, &base_names, &entry)?;
    let files_sources: Vec<String> = files.values().map(|b| String::from_utf8_lossy(b).into_owned()).collect();
    let route_links = match a.routes.any() && route::declared(a.routes, &files_sources) {
        true => route::bridge(a.routes, a.crates.as_deref(), &files_sources, &out, entry_stem(&entry))?,
        false => vec![],
    };
    // Read before anything compiles, so an export no loader could bind safely stops the run here.
    let exported = if a.libs.is_empty() { vec![] } else { exports::exports(&files_sources)? };
    let modules = files.len();
    let graph = module_build::module_graph(files)?;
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
                .chain((!a.libs.is_empty()).then(|| "-fPIC".to_owned()))
                .chain(scalar_flags)
                .chain(a.clang_flag.iter().cloned())
                .collect(),
            output_bin: None,
            extra_roots: vec![],
            prebuilt_stage: None,
            compare_modules: None,
            compare_main_ir: None,
            target_triple: None,
            skip_link: a.compile_only || !a.libs.is_empty(),
            link_flags: lto
                .iter()
                .flat_map(|level| LTO_LINK.iter().map(|f| f.to_string()).chain([format!("-O{level}")]))
                .chain(a.libs.is_empty().then(|| "-no-pie".to_owned()))
                .chain(a.link.iter().cloned())
                .chain(a.libs.is_empty().then(|| route_links.clone()).into_iter().flatten())
                .collect(),
        },
    )?;
    if a.compile_only {
        eprintln!("cinch-project: {stem}: {modules} modules compiled, nothing linked (--compile-only)");
        return Ok((out, work));
    }
    let exe = if a.libs.is_empty() {
        let program = work.made.join(stem);
        fs::copy(&pass.executable, &program).map_err(|e| format!("copy executable: {e}"))?;
        let note = note_build(a, &program, stem, lto.is_some())?;
        work.deliver(&[stem.to_owned(), note])?;
        work.out.join(stem)
    } else {
        let base = Pic { object: &object, sha: &object_sha, target: &target };
        link_library(a, &work, shared.as_deref().unwrap_or(&out), &root, &runtime, &base, lto, stem, &exported, &route_links)?
    };
    eprintln!(
        "cinch-project: {stem}: {modules} modules ({} base), {} compiled, {} reused, {:.1} s -> {}",
        base_names.len(),
        pass.compiled,
        pass.reused + pass.shared_reused,
        started.elapsed().as_secs_f64(),
        exe.display()
    );
    Ok((exe, work))
}

/// The name a built file has in OUT.
fn entry_name(built: &Path) -> &str {
    built.file_name().and_then(|s| s.to_str()).unwrap_or("main")
}

/// Writes `STEM.build.json` beside `exe`, the program as made, and returns that name, to be delivered
/// with it: how `exe` was built, for a timing record to say without being told. It names the program
/// by its digest, so the note of one build is not taken for another's.
fn note_build(a: &Args, exe: &Path, stem: &str, thin: bool) -> Result<String, String> {
    let name = format!("{stem}.build.json");
    let path = exe.with_file_name(&name);
    let digest = sha256::file_hash(exe).map_err(|e| format!("{}: {e}", exe.display()))?;
    let note = json::obj([
        ("sha256", Json::Str(digest)),
        ("opt", Json::Int(a.opt as i128)),
        ("lto", Json::Str(if thin { "thin" } else { "off" }.into())),
        ("scalar_imports", Json::Bool(a.scalar_imports && a.opt > 0)),
    ]);
    fs::write(&path, note.to_pretty() + "\n").map_err(|e| format!("write {}: {e}", path.display()))?;
    Ok(name)
}

fn entry_stem(entry: &Path) -> &str {
    entry.file_stem().and_then(|s| s.to_str()).unwrap_or("main")
}

/// The constructor every library carries (`library-init.ll`), made an object once per build.
const LIBRARY_INIT: &str = include_str!("library-init.ll");

/// Whether the entry module's IR (`main.ll`, beside the entry object that link-objects.json
/// lists first) carries the compiler's own library constructor, as Stage 3 with
/// the Cinch Patch Series' `stage3/0036` emits for a program with exports and no `main`; the driver's
/// `library-init.ll` stands in for it otherwise.
fn entry_has_constructor(objects: &[String]) -> bool {
    objects
        .first()
        .and_then(|entry| fs::read_to_string(Path::new(entry).with_extension("ll")).ok())
        .is_some_and(|ir| ir.contains("@__cinch_reclaim_init"))
}

/// llc beside the clang a build uses, so the constructor and Cinch's own IR go through one
/// LLVM; `llc` from PATH when clang is named without a directory.
fn llc_beside(clang: &str) -> String {
    match Path::new(clang).parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir.join("llc").to_string_lossy().into_owned(),
        _ => "llc".into(),
    }
}

fn run(argv: &[String], what: &str) -> Result<(), String> {
    let out = Command::new(&argv[0]).args(&argv[1..]).output().map_err(|e| format!("{what}: {}: {e}", argv[0]))?;
    if out.status.success() {
        return Ok(());
    }
    let log = String::from_utf8_lossy(&out.stderr);
    let tail: String = log.chars().rev().take(3000).collect::<Vec<_>>().into_iter().rev().collect();
    Err(format!("{what} failed:\n{tail}"))
}

/// The standard library object a library links: the stage's own, or, where it carries
/// absolute addresses in code, a copy compiled once from its IR without them.
struct Pic<'a> {
    object: &'a Path,
    sha: &'a str,
    target: &'a str,
}

/// The prefix data of an apply stub in the library object's IR (`<name>.app`): a magic word
/// and the absolute address of its tail-call twin, which a caller of an unknown function
/// reads to enter the twin (the seed's codegen, `stub_def`). An absolute address in code is
/// a text relocation in a position-independent library, so the copy a library links has both
/// words zero: no caller matches the magic and every one takes the ordinary call, as the
/// seed's codegen arranges itself for a `--shared` build (`tail_apply`).
const STUB_PREFIX: &str = " prefix <{ i64, i64 }> <{ i64 ";
const STUB_PREFIX_CLEARED: &str = " prefix <{ i64, i64 }> <{ i64 0, i64 0 }>";

/// `pic.object`, or the copy without stub prefix addresses, compiled from the `library.ll`
/// beside it into `cache` and kept there for every later build: keyed by the object's hash,
/// clang's version, its arguments and the target, so builds that share a cache share the copy
/// and none takes one made another way. A build that finds another one making it waits for that
/// one, since the compile takes the most memory of a library's build. The copy is read-only,
/// and is trusted as the compiler's own object cache beside it is: whoever can write the cache
/// can replace it.
fn pic_object(pic: &Pic, cache: &Path, clang: &str) -> Result<PathBuf, String> {
    let ll = pic.object.with_file_name("library.ll");
    let version = Command::new(clang).arg("--version").output().map_err(|e| format!("{clang} --version: {e}"))?.stdout;
    let mut hasher = DefaultHasher::new();
    // As the seed assembles the library object (`-O2`, a section per unit), position-independent.
    let flags = ["-target", pic.target, "-O2", "-fPIC", "-ffunction-sections", "-fdata-sections", "-Wno-override-module"];
    (version, flags, STUB_PREFIX_CLEARED).hash(&mut hasher);
    let object = cache.join(format!("library-pic-{}-{:016x}.o", &pic.sha[..16.min(pic.sha.len())], hasher.finish()));
    if object.is_file() {
        return Ok(object);
    }
    fs::create_dir_all(cache).map_err(|e| format!("create {}: {e}", cache.display()))?;
    let lock = object.with_extension("lock");
    let guard = fs::File::create(&lock).map_err(|e| format!("create {}: {e}", lock.display()))?;
    flock_file(&guard, LOCK_EX).map_err(|e| format!("flock {}: {e}", lock.display()))?;
    if object.is_file() {
        return Ok(object);
    }
    let ir = fs::read_to_string(&ll).map_err(|e| format!("read {}: {e}", ll.display()))?;
    let (mut cleared, mut rest, mut stubs) = (String::with_capacity(ir.len()), ir.as_str(), 0);
    while let Some(at) = rest.find(STUB_PREFIX) {
        let body = at + STUB_PREFIX.len();
        let end = rest[body..].find("}>").map(|e| body + e + 2).ok_or("library.ll: an unclosed stub prefix")?;
        cleared.push_str(&rest[..at]);
        cleared.push_str(STUB_PREFIX_CLEARED);
        rest = &rest[end..];
        stubs += 1;
    }
    if stubs == 0 {
        return Ok(pic.object.to_owned());
    }
    cleared.push_str(rest);
    let source = object.with_extension("ll");
    fs::write(&source, cleared).map_err(|e| format!("write {}: {e}", source.display()))?;
    let started = Instant::now();
    let partial = object.with_extension("partial");
    let s = |p: &Path| p.to_string_lossy().into_owned();
    let mut argv = vec![clang.to_owned()];
    argv.extend(flags.map(str::to_owned));
    argv.extend(["-c".into(), s(&source), "-o".into(), s(&partial)]);
    run(&argv, "compile the library object without stub addresses")?;
    fs::set_permissions(&partial, fs::Permissions::from_mode(0o444)).map_err(|e| format!("chmod {}: {e}", partial.display()))?;
    fs::rename(&partial, &object).map_err(|e| format!("rename {}: {e}", partial.display()))?;
    let _ = fs::remove_file(&source);
    eprintln!("cinch-project: library object: {stubs} stub prefixes cleared, {:.1} s -> {}", started.elapsed().as_secs_f64(), object.display());
    Ok(object)
}

/// Link the pass's objects (`pass/link-objects.json`), the library object, the runtime
/// archive and the constructor into `OUT/lib<stem>.so` and `.a`, as `a.libs` asks, their
/// exports their only global symbols: both come from one relocatable object with every other
/// symbol made local, so a Rust caller's own allocator and std never meet the runtime's.
/// `--link` arguments go to a shared library's link; a static library's caller links what it
/// needs. Beside them goes the exports manifest, and with `--route python` the wheel. A
/// route bridge (`route`: its object, then the native libraries it needs) joins the merged
/// object, its symbols made local with the rest; its native libraries go to a shared
/// library's link, and a static library's caller links them.
#[allow(clippy::too_many_arguments)]
fn link_library(a: &Args, work: &Work, cache: &Path, root: &Path, runtime: &Path, base: &Pic, lto: Option<usize>, stem: &str, exports: &[exports::Export], route: &[String]) -> Result<PathBuf, String> {
    if exports.is_empty() {
        return Err("--lib: the entry and its modules declare no `foreign export ccall`".into());
    }
    let clang = env::var("CINCH_CLANG").unwrap_or_else(|_| "clang".into());
    let (out, made) = (work.dir.as_path(), work.made.as_path());
    let pass = out.join("pass");
    let path = pass.join("link-objects.json");
    let text = fs::read_to_string(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let doc = json::parse(&text).map_err(|e| format!("{}: {}", path.display(), e.0))?;
    let doc = doc.as_object().ok_or_else(|| format!("{}: not an object", path.display()))?;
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
    let s = |p: &Path| p.to_string_lossy().into_owned();
    if !entry_has_constructor(&objects) {
        let init_ll = lib_dir.join("library-init.ll");
        let init_o = lib_dir.join("library-init.o");
        fs::write(&init_ll, LIBRARY_INIT).map_err(|e| format!("write {}: {e}", init_ll.display()))?;
        run(
            &[llc_beside(&clang), format!("-mtriple={}", base.target), "-relocation-model=pic".into(), "-filetype=obj".into(),
              s(&init_ll), "-o".into(), s(&init_o)],
            "make the library constructor an object",
        )?;
        objects.push(s(&init_o));
    }
    objects.push(s(&pic_object(base, &cache.join("library-pic"), &clang)?));
    objects.extend(route.first().cloned());
    let name = format!("lib{}", stem.replace('-', "_"));
    let started = Instant::now();
    // One relocatable object first, ld.lld -r running ThinLTO over bitcode inputs and
    // taking the runtime archive's members as the objects need them; then every symbol
    // but the exports made local. Stage 3's symbol names carry `@` (`data/list.map@RO`),
    // which an ELF linker reads as a symbol version, so a global one cannot reach a
    // shared library's link: localizing first is what lets it link at all.
    let merged = lib_dir.join(format!("{name}.o"));
    let mut argv = vec!["ld.lld".to_owned(), "-r".into()];
    // The runtime entry points a caller uses after a call (a `Bytes` result read and released,
    // the leak check), linked in whether or not the library's own code calls them.
    let runtime_symbols = exports::runtime_symbols(stem, exports);
    for (_, runtime, _) in &runtime_symbols {
        argv.extend(["-u".into(), (*runtime).to_owned()]);
    }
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
    let mut symbols: Vec<&str> = exports.iter().map(|e| e.symbol.as_str()).collect();
    let mut objcopy = vec!["llvm-objcopy".to_owned()];
    // Renamed in the one relocatable object, so the runtime's own calls follow the new name.
    // The keep list holds both spellings: it is matched whether objcopy renames first or not.
    for (_, runtime, library) in &runtime_symbols {
        objcopy.push(format!("--redefine-sym={runtime}={library}"));
        symbols.extend([*runtime, library.as_str()]);
    }
    fs::write(&keep, symbols.join("\n") + "\n").map_err(|e| format!("write {}: {e}", keep.display()))?;
    objcopy.extend([format!("--keep-global-symbols={}", s(&keep)), s(&merged)]);
    run(&objcopy, "localize the library's symbols")?;
    let mut built = vec![];
    for kind in &a.libs {
        built.push(match kind {
            Lib::Shared => {
                let lib = made.join(format!("{name}.so"));
                // lld refuses a text relocation in a shared library unless told `-z notext`,
                // which this link never says: a library that links has none.
                let mut argv = vec![clang.clone(), "-shared".into(), "-fuse-ld=lld".into(), "-Wl,--gc-sections".into()];
                argv.extend([s(&merged), "-o".into(), s(&lib)]);
                argv.extend(["-ldl".into(), "-lpthread".into(), "-lm".into()]);
                argv.extend(a.link.iter().cloned());
                argv.extend(route.iter().skip(1).cloned());
                run(&argv, "link the shared library")?;
                ("shared", lib)
            }
            Lib::Static => {
                let lib = made.join(format!("{name}.a"));
                run(&["llvm-ar".into(), "rcs".into(), s(&lib), s(&merged)], "archive the static library")?;
                ("static", lib)
            }
        });
    }
    let files: Vec<(&str, String)> = built
        .iter()
        .map(|(kind, lib)| (*kind, lib.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()))
        .collect();
    let manifest = made.join(format!("{name}.exports.json"));
    let doc = exports::manifest(stem, &files, exports);
    fs::write(&manifest, doc.to_pretty() + "\n").map_err(|e| format!("write {}: {e}", manifest.display()))?;
    let names: Vec<String> = exports.iter().map(|e| e.name()).collect();
    eprintln!("cinch-project: {name}: exports {} ({:.1} s to link)", names.join(", "), started.elapsed().as_secs_f64());
    let mut results: Vec<String> = files.iter().map(|(_, file)| file.clone()).collect();
    results.push(format!("{name}.exports.json"));
    if a.wheel {
        let shared = built.iter().find(|(k, _)| *k == "shared").map(|(_, l)| l).ok_or("--route python: no shared library")?;
        results.push(wheel(a, work, base.target, stem, shared, &manifest)?);
    }
    for (kind, dir) in [("pypi", &a.make_pypi), ("cargo", &a.make_cargo), ("prefix", &a.make_prefix)] {
        let Some(dir) = dir else { continue };
        if !route.is_empty() {
            // The notices a package carries name what the driver links; a bridge's crates are
            // the program's own choice, and their licences are not gathered yet.
            return Err(format!("--make-{kind}: a library that calls crates or Python through a route cannot be packaged yet"));
        }
        let find = |want: &str| built.iter().find(|(k, _)| *k == want).map(|(_, l)| l.clone());
        let library = find(if kind == "cargo" { "static" } else { "shared" }).ok_or("--make-*: no library")?;
        let static_lib = if kind == "prefix" { find("static") } else { None };
        let libdir = if kind == "prefix" { a.prefix_libdir.as_deref() } else { None };
        publish(kind, dir, out, root, base.target, stem, &library, static_lib.as_deref(), libdir, &manifest)?;
    }
    work.deliver(&results)?;
    Ok(work.out.join(&results[0]))
}

/// The fixed files of the Python route: the package's `__init__.py` and the script that packs
/// a wheel (project/python/).
const PYTHON_LOADER: &str = include_str!("../python/cinch_library.py");
const PYTHON_WHEEL: &str = include_str!("../python/wheel.py");

/// `OUT/wheels/<stem>-<version>-py3-none-<platform>.whl`, packed by Python's own zipfile
/// (`CINCH_PYTHON`, `python3` unless set), its platform tag from the target triple.
fn wheel(a: &Args, work: &Work, target: &str, stem: &str, shared: &Path, manifest: &Path) -> Result<String, String> {
    let arch = target.split('-').next().unwrap_or("x86_64");
    let platform = if target.contains("linux") { format!("linux_{arch}") } else { return Err(format!("--route python: no wheel platform tag for {target}")) };
    let dir = work.dir.join("python");
    fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let (loader, packer) = (dir.join("cinch_library.py"), dir.join("wheel.py"));
    fs::write(&loader, PYTHON_LOADER).map_err(|e| format!("write {}: {e}", loader.display()))?;
    fs::write(&packer, PYTHON_WHEEL).map_err(|e| format!("write {}: {e}", packer.display()))?;
    let python = env::var("CINCH_PYTHON").unwrap_or_else(|_| "python3".into());
    let s = |p: &Path| p.to_string_lossy().into_owned();
    let name = stem.replace('-', "_");
    run(
        &[python, "-I".into(), s(&packer), s(&work.made.join("wheels")), name.clone(), a.package_version.clone(), platform.clone(),
          s(&loader), s(shared), s(manifest)],
        "pack the wheel",
    )?;
    let wheel = format!("wheels/{name}-{}-py3-none-{platform}.whl", a.package_version);
    eprintln!("cinch-project: {}", work.out.join(&wheel).display());
    Ok(wheel)
}

/// The fixed files a package is made from, laid out as in project/ (publish/publish.py reads
/// them there), and the licence of the driver's own code, which the macro's crate carries.
const PUBLISH_FILES: &[(&str, &str)] = &[
    ("publish/publish.py", include_str!("../publish/publish.py")),
    ("publish/debian/rules", include_str!("../publish/debian/rules")),
    ("publish/setup.py", include_str!("../publish/setup.py")),
    ("publish/THIRD-PARTY-NOTICES.md", include_str!("../publish/THIRD-PARTY-NOTICES.md")),
    ("python/cinch_library.py", PYTHON_LOADER),
    ("rust/build.rs", include_str!("../rust/build.rs")),
    ("rust/lib.rs", include_str!("../rust/lib.rs")),
    ("rust/exports/Cargo.toml", include_str!("../rust/exports/Cargo.toml")),
    ("rust/exports/src/lib.rs", include_str!("../rust/exports/src/lib.rs")),
    ("LICENSE", include_str!("../LICENSE")),
    ("rust/exports/NOTICE", include_str!("../rust/exports/NOTICE")),
];

/// `DIR`, a PyPI project (`kind` pypi), a cargo workspace (cargo) or an install prefix
/// (prefix, which takes the static library too), laid out by
/// project/publish/publish.py from the fixed files, the library and its manifest, and the
/// metadata in `root`'s package.toml.
#[allow(clippy::too_many_arguments)]
fn publish(kind: &str, dir: &Path, out: &Path, root: &Path, target: &str, stem: &str, library: &Path, static_lib: Option<&Path>, libdir: Option<&str>, manifest: &Path) -> Result<(), String> {
    let files = out.join("publish-files");
    for (name, text) in PUBLISH_FILES {
        let path = files.join(name);
        fs::create_dir_all(path.parent().unwrap_or(&files)).map_err(|e| format!("create {}: {e}", path.display()))?;
        fs::write(&path, text).map_err(|e| format!("write {}: {e}", path.display()))?;
    }
    let python = env::var("CINCH_PYTHON").unwrap_or_else(|_| "python3".into());
    let s = |p: &Path| p.to_string_lossy().into_owned();
    let dir = env::current_dir().map_err(|e| format!("current directory: {e}"))?.join(dir);
    let mut argv = vec![python, "-I".into(), s(&files.join("publish/publish.py")), kind.into(), s(&dir), "--root".into(), s(root),
          "--stem".into(), stem.into(), "--target".into(), target.into(), "--library".into(), s(library),
          "--manifest".into(), s(manifest), "--files".into(), s(&files)];
    if let Some(lib) = static_lib {
        argv.extend(["--static".into(), s(lib)]);
    }
    if let Some(rel) = libdir {
        argv.extend(["--libdir".into(), rel.into()]);
    }
    run_shown(&argv, &format!("--make-{kind}"))
}

/// Run `argv` with its output shown as it comes, for a step whose report the caller reads.
fn run_shown(argv: &[String], what: &str) -> Result<(), String> {
    let status = Command::new(&argv[0]).args(&argv[1..]).status().map_err(|e| format!("{what}: {}: {e}", argv[0]))?;
    if status.success() { Ok(()) } else { Err(format!("{what} failed ({status})")) }
}

fn main() {
    if env::args().nth(1).as_deref() == Some("describe") {
        describe::forward();
    }
    process::exit(status(&parse_args()))
}

/// Builds, runs what was built when asked to, and gives the status to exit with. The place built
/// in is let go before this returns, since `process::exit` drops nothing.
fn status(a: &Args) -> i32 {
    let (exe, work) = match build(a) {
        Ok(built) => built,
        Err(e) => {
            // module_build names the entry `Main.cinch`; a diagnostic points at its real file.
            eprintln!("cinch-project: {}", e.replace("(in Main.cinch:", &format!("(in {}:", a.entry.display())));
            return 1;
        }
    };
    if !a.run {
        return 0;
    }
    let ran = work.own_copy(entry_name(&exe)).and_then(|(program, _held)| {
        Command::new(&program).args(&a.program_args).status().map_err(|e| format!("run {}: {e}", program.display()))
    });
    match ran {
        Ok(status) => status.code().unwrap_or(128),
        Err(e) => {
            eprintln!("cinch-project: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    /// `project/LICENSE` is a copy of the repository's, so that `project/` builds shipped alone.
    /// Where the repository's own is beside it, the two are the same file.
    #[test]
    fn licence_is_the_repositorys() {
        let own = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let Ok(repository) = std::fs::read_to_string(own.join("../LICENSE")) else { return };
        assert_eq!(include_str!("../LICENSE"), repository, "copy LICENSE over project/LICENSE again");
    }
}
