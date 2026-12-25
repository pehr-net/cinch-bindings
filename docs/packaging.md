# A port's library for its users: four packages from one build

A proposal, for the hub and Pehr to settle before anything is built. Building it waits for the
export pilot (cinch-ports `exports/work`, docs/callable.md) to make one wheel and one crate
work for DEFLATE inflate.

The question: a port's library reaches users who never install Cinch through four channels,
PyPI, crates.io, Debian and Nix. What does each package hold, which tool makes it, and what
does it read from the port? Packaging the Cinch toolchain itself (the private runner's deb.py, for
our own VMs) is out of scope.

## The answer in brief

- a1. **One build of the library per target, four thin packages over it.** The library is
  built once from the port's exports module by `cinch-project`: a shared object, a static
  archive and the exports manifest. Each ecosystem gets that library plus the fixed loader
  (Python) or the fixed build script and macro (Rust). Nothing in a package is written per
  port.
- a2. **The PyPI wheel and the crate stay as `--make-pypi` and `--make-cargo` make them**,
  with the gaps in d1 closed. They carry the library prebuilt, so a user needs no Cinch
  compiler.
- a3. **Debian and Nix build from source.** Both ecosystems expect a package built from source
  in their own builder. So the Debian and Nix packages build the library with a pinned Cinch
  compiler and only reuse the layout. Neither can go into Debian's archive or nixpkgs until
  Cinch itself is packaged there. Until then they live in our apt repository and in a flake
  of ours.
- a4. **Data is rendered and code is fixed.** pyproject.toml, Cargo.toml, debian/control and
  debian/changelog are data, rendered with the "DO NOT CHANGE" header. debian/rules and the
  Nix function are code, so each is one fixed file in cinch-bindings that reads the port's
  data when it runs. Nothing is rendered per port.

## d1. Audit of `--make-pypi` and `--make-cargo`

Read from `project/publish/publish.py`, `project/rust/build.rs` and `project/src/main.rs` at
cinch-bindings main 8e42599.

What holds:

- e1. **Licence.** The SPDX expression is the port's own licence plus what every library
  links: `Apache-2.0 WITH LLVM-exception AND Apache-2.0 AND MIT AND Unlicense`, for Cinch's
  runtime and standard library, Rust's standard library and compiler-rt. Each package ships
  LICENSE, the port's NOTICE (`[publish] notices`) and THIRD-PARTY-NOTICES.md. Apache-2.0's
  requirement that NOTICE travel with the work is met for the port's crate and the wheel.
- e2. **No Cinch compiler for the user.** The wheel needs Python 3.9 or later and nothing
  else, because ctypes calls the library. The crate needs cargo and the platform linker.
  build.rs links `prebuilt/<target>/` and the C library's system libraries, and refuses
  any other target by name.
- e3. **Size.** The crate's static library is cut to what the exports reach (`ld.bfd -r
  --gc-sections`, then `llvm-objcopy`). For cinch-arrow, 81.2 MB becomes 2.8 MB and a
  514 KB `.crate`, well under crates.io's 10 MiB limit.
- e4. **Prebuilt, never an sdist.** That is right for a binary-only project: an sdist would
  carry the same binary and install it on any platform.

What is missing or wrong:

- f1. **The macro crate ships no NOTICE.** `cinch-exports` copies cinch-bindings' LICENSE
  but not its NOTICE (`Copyright 2026 Pehr Anderson ... Not affiliated with or endorsed by
  the Cinch project`). Apache-2.0 section 4(d) asks for it in every redistribution. The fix
  is one line: add NOTICE to its `include` and copy it.
- f2. **The shared library has no SONAME.** The link (`clang -shared -fuse-ld=lld
  -Wl,--gc-sections`, main.rs:528) passes no `-Wl,-soname`. The wheel doesn't care, because
  the loader opens the file by path. A Debian shared-library package does: its package name
  and dpkg-shlibs both read the SONAME (g3). Proposed: `lib<stem>.so.<major>`, taken from
  package.toml's version.
- f3. **Not reproducible yet.** Nothing sets `SOURCE_DATE_EPOCH`, so the wheel's zip entries
  carry the build time (setuptools' `bdist_wheel` honours the variable when it is set). The
  shared object in the wheel is not stripped the way the crate's archive is. If the compiler
  writes its build directory into debug information (`/var/lib/cinch-arrow/work/...`), the
  wheel carries that path and changes from one VM to the next. Neither is checked. Proposed:
  set `SOURCE_DATE_EPOCH` to the port commit's time; strip the shared object as the archive
  is stripped, plus `-ffile-prefix-map` for any path left; and compare two builds on two VMs
  with `diffoscope` (Debian's reproducible-builds tool). `cargo package` already normalises
  file times, and `llvm-ar` writes deterministic archives by default. The library's bytes
  are the open question.
- f4. **The wheel's glibc floor comes from its link, not from Cinch.** cinch-compression's
  library, linked on Ubuntu 26.04 (glibc 2.43), needs glibc 2.39 for two symbols, `pidfd_spawnp`
  and `pidfd_getpid`. Both come with Rust's standard library, which uses them to start processes
  and can do without them: the symbols are weak. The library cannot: its version record names
  `GLIBC_2.39` as a plain requirement (`readelf -V`, flags none), so an older loader should refuse
  the whole file. The next needs are 2.34 (`pthread_key_create` and its siblings) and 2.33
  (`stat64`, `fstat64`), which are older functions given new versions there. So a link against an
  older glibc's files should lower the floor, with the Cinch compile unchanged. The crate names no
  glibc version: its archive is linked on the user's machine. All of this is from reading the
  library; nothing has been run on an older system.
- f5. **Our own TOML writer.** `toml_lines` exists because tomli-w was not on the build
  hosts. Ubuntu 26.04 carries `python3-tomli-w` (1.2.0). Proposed: add it to
  infra/conf.py's packages and drop `toml_lines`. Not urgent, but it is exactly the own
  code our "use the maintained package" rule forbids.
- f6. **auditwheel, patchelf and twine are still not on the hosts**, as project/README.md
  already says. Without them no wheel PyPI would accept has ever been made.
- f7. **One target only.** Only x86_64-unknown-linux-gnu is built. aarch64 and musl each
  need a build of their own. This is not a defect, but it is the first thing a user on a Mac
  or an ARM server will hit.

## d2. Debian

How Debian packages each kind today:

- **Rust libraries** are packaged by `debcargo` as `librust-<crate>-dev`. It holds the crate's
  source under `/usr/share/cargo/registry/`, so Debian's Rust programs build against it
  offline. Native code a crate links comes from a separate C library package, which the
  crate's `-sys` build script finds through pkg-config.
- **Python libraries** are built by `pybuild` (`dh --with python3 --buildsystem=pybuild`,
  with `pybuild-plugin-pyproject` for a pyproject.toml) as `python3-<name>`. A Python
  package over a C library depends on that library's runtime package and loads it from the
  system.
- **Policy** wants everything in main built from source, by Debian's own tools, from the
  source package. A prebuilt binary inside a source package is not acceptable there.

So a Cinch library fits the shape Debian already uses for a C library with bindings: the
native library once, and the languages over it.

| package | holds | built by |
|---|---|---|
| `libcinch-<port><major>` | `lib<stem>.so.<major>` | the Cinch compiler, from the port's source |
| `libcinch-<port>-dev` | the `.so` link, the static `.a`, `exports.json`, a pkg-config file | the same build |
| `python3-cinch-<port>` | the fixed loader, pointed at the system library | pybuild |
| `librust-cinch-<port>-dev` | the crate's source; its build.rs finds the system library through pkg-config | debcargo |

- g1. **The source package is the port's tree with the Cinch compiler as a Build-Depends.**
  `debian/rules` is one fixed file from cinch-bindings (dh with a `--buildsystem` that calls
  `cinch-project`), copied under the COPIED header. debian/control, debian/changelog and
  debian/copyright are rendered data. debian/copyright uses the DEP-5 format, from
  package.toml's licence and THIRD-PARTY-NOTICES.md.
- g2. **The compiler package is the private runner's deb.py output**, served from our apt
  repository. That makes Debian packaging of ports depend on that toolchain package, which
  is in scope for the private runner, not here.
- g3. **Needs f2 (the SONAME)** for the library package name and `dpkg-shlibdeps`.
- g4. **The Rust package needs a second build.rs mode**: link a system library found by
  pkg-config rather than `prebuilt/`. It is one more branch in the fixed script, chosen by
  the crate's feature or an environment variable, as `-sys` crates do (for example
  `LIBZ_SYS_STATIC`).
- g5. **Where it goes:** our apt repository, built on a VM by `sbuild` in a clean chroot.
  Debian proper needs the Cinch compiler in Debian first, which nobody has asked for.

## d3. Nix

- i1. **One derivation of the library**, built with the Cinch compiler as a build input:
  `out` holds the shared object, `dev` the archive, `exports.json` and a pkg-config file.
  The compiler is itself a derivation in the same flake: upstream Cinch at the pinned
  commit with the series' patches applied (`patches = [ ... ]`), built through stage 3.
  `flake.lock` pins both, so a user's build is exactly the commit we tested.
- i2. **Python:** `python3Packages.buildPythonPackage` (`pyproject = true`) over the fixed
  loader, with the library derivation as a dependency, pointed at its path.
- i3. **Rust: there is no library package to make.** The task's `buildRustPackage` builds
  Rust programs; Nix does not package Rust library crates on their own. A Rust program
  under Nix fetches its crates from its own Cargo.lock (`importCargoLock`). The right shape
  is the g4 build.rs mode plus the library derivation in `buildInputs`: a Nix-built Rust
  program depending on the crate links the system library, as any `-sys` crate does under
  Nix. The flake also offers a dev shell with the library and pkg-config.
- i4. **Configure, not generate.** A Nix expression is code, so no per-port `.nix` file is
  rendered. cinch-bindings carries one fixed flake with a function `cinchPort { src; }`.
  It reads the port's `package.toml` (`builtins.fromTOML`) and `port.json`
  (`builtins.fromJSON`) when it evaluates, and returns the library, the Python package and
  the checks. A port's own flake, if it has one, is four lines calling that function. This
  corrects the brief's "a rendered Nix expression is generated data": it would be generated
  code, and the function reading the data is the configured form.
- i5. **Licence metadata** maps the SPDX expression with `lib.getLicenseFromSpdxId`, one
  licence per term.

## d4. Rules every target follows

- j1. **Data is rendered with the header, code is copied with its own.** Rendered:
  pyproject.toml, Cargo.toml, debian/control, debian/changelog, debian/copyright,
  `<stem>.pc`. Copied from cinch-bindings, under `DO NOT CHANGE - Copied by cinch-project
  from X`: the loader, build.rs, lib.rs, the macro, debian/rules, the Nix function.
  publish.py's `fresh` already refuses a directory holding files it did not write; the
  Debian tree follows the same rule.
- j2. **Each ecosystem's maintained tool does the building and the checking:** setuptools,
  auditwheel and twine; cargo; dpkg-buildpackage, sbuild, lintian and autopkgtest; nix
  build and nix flake check; diffoscope for reproducibility. Our code only lays out files
  and reads the port's data.
- j3. **Nothing is published by any step.** PyPI, crates.io and a public apt or Nix cache
  are Pehr's decision per item, as project/README.md's "Publishing, step by step" already
  says. Our own apt repository on devops counts as private.

## d5. What each target reads, and how it is tested

**Read from the port, with no new file:**

| source | key | PyPI | crates.io | Debian | Nix |
|---|---|---|---|---|---|
| package.toml | `version`, `description`, `license`, `license-file` | yes | yes | yes (copyright, changelog) | yes (meta) |
| package.toml `[publish]` | `readme`, `notices`, `authors`, URLs, `keywords` | yes | yes | description, copyright | meta |
| package.toml `[publish]` | `classifiers`, `requires-python` | yes | | | |
| package.toml `[publish]` | `categories` | | yes | | |
| port.json `exports` (pilot's a2) | module, crate and PyPI names, effects | yes | yes | package names | attribute names |

**New keys, proposed:**

- k1. `[publish] maintainer`, a name with an email. Debian's Maintainer field requires one;
  `authors` carries none.
- k2. `[publish] debian-section` (default `libs` and `python`/`rust` per binary package), and
  nothing else Debian-specific. The rest of debian/control comes from the fixed layout.
- k3. `exports.packages` in port.json: which of the four targets a port offers, default all
  four. The kit's `exports` step builds each one named.

**Tests.** All four run the same route conformance cases (the pilot's `conformance/routes/`,
read by the fixed `check.py` and `check.rs`) against the installed package, not the build
tree:

- l1. **PyPI:** the wheel `pip install --no-index` into a fresh venv, then check.py. This is
  what `stage3.py package` already does for cinch-arrow's `sum`.
- l2. **crates.io:** `bench/publish-consumer` generalised. It is a crate that depends on the
  port's crate by version alone, built through `[patch.crates-io]` from the unpacked
  `.crate` with no Cinch compiler in its environment, running check.rs.
- l3. **Debian:** `debian/tests/control` (autopkgtest) installs the built `.deb`s in a clean
  chroot and runs check.py against `python3-cinch-<port>` and check.rs against
  `librust-cinch-<port>-dev`. lintian runs on the result.
- l4. **Nix:** the flake's `checks` run check.py and check.rs against the built packages, so
  `nix flake check` runs the cases. `nix build --rebuild` checks the library rebuilds bit
  for bit.
- l5. **Reproducibility (f3)** for the wheel and the crate: two builds, on chatg and cincha,
  compared by diffoscope.

## For the hub and Pehr to settle

- h1. **The four recommendations below.** Each needs Pehr's yes or no.
- h2. **Debian and Nix build from source** with our pinned Cinch compiler, in our apt
  repository and our flake, rather than repackaging the prebuilt library. This is the only
  form either ecosystem accepts in its own archive later.
- h3. **The Nix function in place of a rendered expression (i4)**, and the corrected Rust
  shape under Nix (i3).
- h4. **The audit's fixes go first, ahead of the export pilot's packaging:** NOTICE in the
  macro crate (f1), a SONAME (f2), `SOURCE_DATE_EPOCH` and a stripped shared object (f3),
  tomli-w on the hosts (f5).
- h5. **The new keys** k1 to k3.

## Recommendations for the first release

Nothing here is registered or published. m1 to m4 are in the order to do them.

### m1. The glibc floor: `manylinux_2_28`

- **Do:** link the wheel's library against the files of glibc 2.28, as PyPA's `manylinux_2_28`
  image (AlmaLinux 8) carries them, on a build VM. Compile as today. Then install the wheel and
  build the crate inside that image, and run the route cases there: it has never had Cinch, so
  the same run is the clean-machine test nobody has made.
- **Why:** it is the image Python's own wheel builder, cibuildwheel, uses by default, and
  AlmaLinux 8 has security support until May 2029. The 2.39 floor exists only because our build
  host is new (f4). **Not tested yet:** whether the link works, and whether both packages pass there.
- **What it costs users:** nothing for anyone with glibc 2.28 or later. Staying at 2.39 would
  refuse the wheel on Ubuntu 22.04, Debian 12, RHEL 8 and 9 and Amazon Linux 2023, and pip would
  say only that no matching distribution was found.
- **What it costs us:** the image, or its glibc packages, kept on a build VM at a pinned version.
- **If the link does not work:** `manylinux_2_34`, which drops RHEL 8.

### m2. Other targets: 64-bit ARM Linux next, then Apple Silicon

- **Do:** release for x86-64 Linux first. Add `aarch64-unknown-linux-gnu` second and
  `aarch64-apple-darwin` third, each only once the route cases have passed on that hardware.
  Leave out musl (Alpine), Intel Macs and Windows until somebody asks.
- **Why:** Cinch's own targets page lists both ARM targets as run, not only compiled, and its
  downloads cover them. The same page has Intel Macs as not yet run. ARM Linux needs only one more
  build of what we have. The Mac needs a Mac to test on and a second form of our link step, which
  is written for Linux's linker and tools.
- **What it costs users:** until then pip finds no wheel on an ARM server or a Mac, and cargo
  stops with our build script's message naming the target. Neither can fall back to building from
  source, since that takes a Cinch compiler.
- **What it costs us:** an ARM machine to build and test on, which our VMs are not.

### m3. Type stubs: yes, written into the wheel from the exports list

- **Do:** have the package step write `__init__.pyi` and `py.typed` into the wheel from the same
  exports list the loader reads, and check it with mypy's `stubtest` in the `exports` step.
- **Why:** the loader makes the functions when it is imported, so an editor or a type checker,
  which reads files and runs nothing, sees an empty module. `help()` and a running session are
  right already.
- **What it costs users:** without it, no completion or argument checking in an editor, and an
  error from mypy at the import until they silence it. With it, nothing.
- **What needs a ruling:** our rule is never to generate code. A stub declares types and never
  runs, it is made afresh for every wheel, and nobody edits or keeps a copy, so this page takes it
  as data, like the exports list. If Pehr reads it as code, the answer is no stub, and the
  package's page says so.

### m4. Names: `cinch-<library>` on both, after asking Cinch's authors

- **Do:** use the port's own name on PyPI and crates.io alike, `cinch-compression`, imported as
  `cinch_compression`. Before registering any, ask Cinch's authors whether they mind their
  language's name in ours. Rename the shared macro crate from `cinch-exports` to
  `cinch-bindings-macros`.
- **Why:** it is the repository's name and what the packages already use, and it says what the
  library is. But neither registry has namespaces, so nothing in the name tells a user that these
  are not the Cinch project's own. Asking first is cheap; a published name cannot be taken back
  without every user changing their imports. `cinch-exports` is the name most likely to be wanted
  by the language itself, and users never type it.
- **What it costs users:** some will take the packages for official. Each page's first paragraph
  should say they are independent, as NOTICE does.
- **Not checked:** whether the names are free. That means asking the registries about names we
  have not announced, so it waits for Pehr.
- **Before the first crate:** the macro crate is published once, ahead of every library, since
  each pins it by exact version. A change to it then needs a new version, and its `repository`
  still names cinch-arrow.
