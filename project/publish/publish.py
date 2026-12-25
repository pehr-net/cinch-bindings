"""Lay out a Cinch library as a PyPI project or a crates.io crate: run by cinch-project
(`--make-pypi DIR`, `--make-cargo DIR`), not imported.

    python3 -I publish.py pypi|cargo|prefix DIR --root ROOT --stem STEM --target TRIPLE
                          --library LIB [--static LIB] --manifest JSON --files FILES
                          [--libdir REL]
    python3 -I publish.py debian DIR --root ROOT --stem STEM --files FILES

ROOT is the library's source tree: its `package.toml` (Cinch's manifest) gives the name's
version, description and licence, and its `[publish]` table the rest (cinch-arrow's
project/README.md, "Publishing to PyPI and crates.io", names every key). STEM is the entry
file's stem, the package's name on PyPI and crates.io. LIB is the library cinch-project linked
(the shared one for pypi, the static one for cargo) and JSON its exports manifest. FILES is
where the driver wrote its fixed files, laid out as cinch-bindings' `project/` is
(python/cinch_library.py, rust/build.rs, rust/lib.rs, rust/exports/, publish/).

pypi writes DIR as a PyPI project: pyproject.toml, README.md, the licence files, the loader
as `src/<name>/__init__.py` beside the library and `exports.json`, and DIR/dist, the wheel
built from that tree by setuptools' own PEP 517 backend. auditwheel (apt python3-auditwheel,
with patchelf) then gives the wheel its manylinux tag, which PyPI requires, and twine (apt
twine) checks it; where either is missing the run says so and the wheel keeps its
`linux_<arch>` tag, which PyPI refuses. No sdist: the library is prebuilt, so an sdist would
hold the same binary and build it into a wheel on any platform, wrongly.

prefix writes DIR as an install prefix, the layout a Debian package's or a Nix derivation's
install step takes whole: `lib/lib<name>.so.<abi>` with that SONAME and `lib/lib<name>.so`
linking to it, `lib/lib<name>.a` reduced as the crate's is, `lib/lib<name>.exports.json`,
`lib/pkgconfig/<stem>.pc` (relocatable, through `${pcfiledir}`), and the readme and licence
files under `share/doc/<stem>/`. LIB is the shared library and `--static` the static one.
`--libdir REL` puts the libraries and the pkg-config file under REL in place of `lib`, as
Debian's multiarch path (`lib/x86_64-linux-gnu`) wants.

debian writes DIR/debian, the directory a Debian source package of the library builds from, DIR
being the library's source tree: debian/rules, the fixed file publish/debian/rules, which
builds the prefix with cinch-project and installs it; and the data each package needs, from
package.toml: control (`lib<stem><abi>` with the shared library, `lib<stem>-dev` with the
link, the static library, the exports manifest and the pkg-config file), changelog (the
version, dated SOURCE_DATE_EPOCH), copyright (DEP-5, its licence texts from
THIRD-PARTY-NOTICES.md), the packages' install and docs lists, not-installed (the licence file,
whose text copyright holds), and cinch.mk, which tells debian/rules the entry and stem. The
maintainer is `[publish] maintainer`, else DEBFULLNAME and DEBEMAIL, as Debian's own tools take
them. The source format is `3.0 (native)`: the version is package.toml's, with no Debian
revision. LIB, JSON and TRIPLE are not read.

Every shared library this writes is stripped of what no caller's load reads (debug
information, the static symbol table, the bitcode Rust's standard library embeds) and carries
the SONAME `lib<name>.so.<abi>`, `abi` being package.toml's version's first number, or its first two below 1.0;
patchelf sets it, so the version is read in one place. File dates in a wheel or a crate follow
`SOURCE_DATE_EPOCH`, which the caller sets to the port commit's time; unset, the run says the
result is not reproducible. auditwheel's target tag is its own setting, `AUDITWHEEL_PLAT`
(`manylinux_2_28_x86_64`, for one), which PyPA's manylinux images set; unset, auditwheel
gives the widest tag the library's symbol versions allow.

cargo writes DIR as a cargo workspace of two crates: `<stem>`, the library's crate with the
static library and manifest under `prebuilt/<target>/`, which the fixed build script links
with no Cinch compiler, and `cinch-exports`, the macro its root calls, a crate of its own as a
procedural macro must be. The library's crate depends on it by version and path, which
`cargo package --workspace` and crates.io both accept. crates.io refuses a .crate over 10 MiB,
and the static library holds the whole runtime and standard library object, so the crate gets
what the exports reach and nothing more: GNU ld's `-r --gc-sections`, rooted at the exports,
keeps only the sections they reach (lld refuses `--gc-sections` with `-r`), and llvm-objcopy
then strips debug information, the bitcode Rust's standard library embeds (`.llvmbc`) and
every local symbol no relocation names.

Every file written here carries `DO NOT CHANGE` where its format takes a comment, and DIR is
replaced whole by the next run: a DIR that holds anything this did not write is refused.
tomli-w (apt python3-tomli-w, MIT) writes pyproject.toml and Cargo.toml; tomllib reads.
"""

import argparse
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import time
import tomllib

try:
    import tomli_w
except ImportError:
    sys.exit('publish: tomli_w is not installed (apt python3-tomli-w); it writes the packages\' TOML')

HEADER = 'DO NOT CHANGE - Autogenerated by cinch-project --make-{kind}. Edit {source} instead.'
COPIED = 'DO NOT CHANGE - Copied by cinch-project from {source}. Edit that instead.'
# The debian kind runs from a source tree, not through cinch-project, so its files say so.
DEBIAN_HEADER = "DO NOT CHANGE - Autogenerated by cinch-bindings' project/publish/publish.py debian. Edit package.toml instead."
# What every library cinch-project builds links besides its own code, as one SPDX expression:
# Cinch's runtime and standard library, Rust's standard library, compiler-rt's builtins.
# THIRD-PARTY-NOTICES.md names each component and the licence chosen where it offers several.
BUNDLED = 'Apache-2.0 WITH LLVM-exception AND Apache-2.0 AND MIT AND Unlicense'
NOTICES = 'THIRD-PARTY-NOTICES.md'
# crates.io refuses a .crate over 10 MiB.
CRATE_LIMIT = 10 * 1024 * 1024


def fail(message):
    sys.exit(f'publish: {message}')


def config(root):
    """package.toml's fields, and its [publish] table's, with what a package needs checked."""
    path = root / 'package.toml'
    if not path.is_file():
        fail(f'{path}: no package.toml; --make-pypi and --make-cargo read the name\'s version, '
             'description and licence from it')
    doc = tomllib.loads(path.read_text())
    missing = [k for k in ('version', 'description', 'license') if not doc.get(k)]
    if missing:
        fail(f'{path}: {", ".join(missing)} missing')
    publish = doc.get('publish', {})
    files = [doc['license-file']] if doc.get('license-file') else []
    files += publish.get('notices', [])
    for f in files + [publish['readme']] if publish.get('readme') else files:
        if not (root / f).is_file():
            fail(f'{path}: names {f}, which {root} does not hold')
    own = doc['license']
    # Below 1.0 a minor version may change what callers rely on, so it is part of the SONAME.
    first, second = doc['version'].split('.')[:2]
    # A plain list of licences is merged with the bundled ones, each named once; an expression
    # with a choice in it is kept whole.
    ids = own.split(' AND ') if ' OR ' not in own and '(' not in own else [own if ' OR ' not in own else f'({own})']
    return {
        'abi': first if first != '0' else f'0.{second}',
        'version': doc['version'], 'description': doc['description'],
        'license': ' AND '.join(dict.fromkeys(ids + BUNDLED.split(' AND '))),
        'license_files': files, 'readme': publish.get('readme'),
        'authors': publish.get('authors', []), 'repository': publish.get('repository'),
        'homepage': publish.get('homepage'), 'documentation': publish.get('documentation'),
        'keywords': publish.get('keywords', []), 'categories': publish.get('categories', []),
        'classifiers': publish.get('classifiers', []),
        'requires_python': publish.get('requires-python', '>=3.9'),
        'maintainer': publish.get('maintainer'), 'own_license': own, 'notices': publish.get('notices', []),
    }


def fresh(out, marker):
    """Empty `out`, refusing one this did not write (its `marker` file lacks either header)."""
    if out.exists() and any(out.iterdir()):
        first = (out / marker).read_text().split('\n', 1)[0] if (out / marker).is_file() else ''
        if 'DO NOT CHANGE - Autogenerated by cinch-project' not in first and DEBIAN_HEADER not in first:
            fail(f'{out} holds files publish.py did not write; name an empty or new directory')
        shutil.rmtree(out)
    out.mkdir(parents=True, exist_ok=True)


def write(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)


def copy_text(source, dest, label, comment):
    """`source` copied to `dest` under a DO NOT CHANGE line in the file's own comment form."""
    write(dest, comment.format(COPIED.format(source=label)) + '\n' + source.read_text())


def run(argv, **kw):
    print('publish: ' + ' '.join(str(a) for a in argv), flush=True)
    done = subprocess.run([str(a) for a in argv], check=False, **kw)
    if done.returncode:
        fail(f'{argv[0]} failed ({done.returncode})')


def toml(header, tables):
    """`tables` as TOML under the `# header` line, keys whose value is None left out."""
    def clean(v):
        return {k: clean(x) for k, x in v.items() if x is not None} if isinstance(v, dict) else v
    return '# ' + header + '\n\n' + tomli_w.dumps(clean(tables))


def strip(source, dest, conf, name):
    """`source`, a shared library, copied to `dest` stripped and named `lib<name>.so.<abi>`."""
    run(['llvm-objcopy', '--strip-debug', '--strip-unneeded', '--remove-section=.llvmbc',
         '--remove-section=.llvmcmd', source, dest])
    run(['patchelf', '--set-soname', f'lib{name}.so.{conf["abi"]}', dest])


def reproducible():
    """Whether file dates follow SOURCE_DATE_EPOCH, said once per run when they do not."""
    if os.environ.get('SOURCE_DATE_EPOCH'):
        return True
    print('publish: SOURCE_DATE_EPOCH is not set: file dates are the build\'s, so the result is '
          'not reproducible', flush=True)
    return False


def common(conf, root, out):
    """The readme and licence files, beside every package's manifest."""
    if conf['readme']:
        source = root / conf['readme']
        write(out / 'README.md', f'<!-- {COPIED.format(source=conf["readme"])} -->\n\n' + source.read_text())
    for f in conf['license_files']:
        shutil.copyfile(root / f, out / pathlib.Path(f).name)


def third_party(a, out):
    """out/THIRD-PARTY-NOTICES.md: what every library the driver builds links, then each other
    Cinch package compiled into this one, its files whole. Those are the directories of
    $CINCH_PACKAGE_CREDITS, PACKAGE/FILE, which the caller fills; unset, there are none."""
    copy_text(a.files / 'publish' / NOTICES, out / NOTICES, 'project/publish/' + NOTICES, '<!-- {} -->\n')
    credits = os.environ.get('CINCH_PACKAGE_CREDITS')
    if not credits:
        return
    if not pathlib.Path(credits).is_dir():
        fail(f'CINCH_PACKAGE_CREDITS: no directory {credits}')
    with (out / NOTICES).open('a') as f:
        for package in sorted(pathlib.Path(credits).iterdir()):
            f.write(f'\n## {package.name}, compiled into this library\n')
            for file in sorted(package.iterdir()):
                f.write(f'\n{file.name}:\n\n````text\n{file.read_text().rstrip()}\n````\n')


def pypi(a, conf):
    out = a.dir
    fresh(out, 'pyproject.toml')
    name = a.stem.replace('-', '_')
    arch = a.target.split('-')[0]
    if 'linux' not in a.target:
        fail(f'no wheel platform tag for {a.target}')
    package = out / 'src' / name
    copy_text(a.files / 'python/cinch_library.py', package / '__init__.py',
              'project/python/cinch_library.py', '# {}')
    copy_text(a.files / 'publish/setup.py', out / 'setup.py', 'project/publish/setup.py', '# {}')
    strip(a.library, package / a.library.name, conf, name)
    shutil.copyfile(a.manifest, package / 'exports.json')
    common(conf, a.root, out)
    third_party(a, out)
    project = {
        'name': a.stem, 'version': conf['version'], 'description': conf['description'],
        'readme': 'README.md' if conf['readme'] else None,
        'license': conf['license'],
        'license-files': [pathlib.Path(f).name for f in conf['license_files']] + [NOTICES],
        'authors': [{'name': n} for n in conf['authors']] or None,
        'requires-python': conf['requires_python'],
        'keywords': conf['keywords'] or None, 'classifiers': conf['classifiers'] or None,
    }
    project['urls'] = {k.title(): conf[k] for k in ('homepage', 'repository', 'documentation') if conf[k]} or None
    tables = {
        'build-system': {'requires': ['setuptools>=77'], 'build-backend': 'setuptools.build_meta'},
        'project': project,
        'tool': {
            # The package is the loader beside a prebuilt library and its manifest.
            'setuptools': {'package-dir': {'': 'src'}, 'packages': [name], 'include-package-data': False,
                           'package-data': {name: [a.library.name, 'exports.json']}},
            # The platform the wheel is built for, which auditwheel narrows to a manylinux tag;
            # setup.py makes the wheel platlib, tagged `py3-none`, since ctypes calls it.
            'distutils': {'bdist_wheel': {'plat-name': f'linux_{arch}'}},
        },
    }
    write(out / 'pyproject.toml', toml(HEADER.format(kind='pypi', source='package.toml'), tables))
    dist = out / 'dist'
    dist.mkdir()
    # setuptools' PEP 517 hook, as pip or `python -m build` would call it.
    run([sys.executable, '-I', '-c', 'import sys; from setuptools import build_meta as b; '
         'print(b.build_wheel(sys.argv[1]))', dist], cwd=out)
    for litter in [out / 'build', *(out / 'src').glob('*.egg-info')]:
        shutil.rmtree(litter, ignore_errors=True)
    wheel = next(dist.glob('*.whl'))
    if shutil.which('auditwheel'):
        plat = os.environ.get('AUDITWHEEL_PLAT')
        print(f'publish: auditwheel target {plat or "the widest the library allows"} (AUDITWHEEL_PLAT)', flush=True)
        run(['auditwheel', 'show', wheel])
        run(['auditwheel', 'repair', '--wheel-dir', dist, wheel])
        wheel.unlink()
    else:
        print(f'publish: no auditwheel on this host (apt python3-auditwheel, patchelf): {wheel.name} keeps '
              f'its linux_{arch} tag, which PyPI refuses', flush=True)
    if shutil.which('twine'):
        run(['twine', 'check', '--strict', *sorted(dist.glob('*.whl'))])
    else:
        print('publish: no twine on this host (apt twine): the distribution is not checked', flush=True)
    for w in sorted(dist.iterdir()):
        print(f'publish: {w} ({w.stat().st_size} bytes)')


def kept(manifest):
    """Every symbol a loader binds: the exports, and the runtime entry points the manifest names
    (the leak check, and what reads and releases a `Bytes` result)."""
    doc = json.loads(manifest.read_text())
    return [*(e['symbol'] for e in doc['exports']), *doc.get('runtime', {}).values()]


def reduce(library, archive, exports):
    """`archive`, the static `library` cut to what `exports`, the kept symbols, reach: its one member, the object
    the driver merged with every symbol but the exports local, collected from the exports
    (sections nothing reaches dropped; a constructor's `.init_array` is always kept), then
    stripped of what no caller's link reads. The exports stay global, as the driver left them."""
    with tempfile.TemporaryDirectory(dir=archive.parent) as work:
        work = pathlib.Path(work)
        members = subprocess.run(['llvm-ar', 't', library], check=True, capture_output=True, text=True).stdout.split()
        if len(members) != 1:
            fail(f'{library}: {len(members)} members; the driver archives one merged object')
        run(['llvm-ar', 'x', '--output', work, library])
        merged, collected, stripped = work / members[0], work / 'collected.o', work / members[0]
        run(['ld.bfd', '-r', '--gc-sections', *[f'--undefined={s}' for s in exports], merged, '-o', collected])
        run(['llvm-objcopy', '--strip-debug', '--strip-unneeded', '--remove-section=.llvmbc',
             '--remove-section=.llvmcmd', '--remove-section=.llvm_addrsig', collected, stripped])
        run(['llvm-ar', 'rcs', archive, stripped])
    print(f'publish: {archive.name}: {library.stat().st_size} bytes, {archive.stat().st_size} as packed')


def cargo(a, conf):
    out = a.dir
    fresh(out, 'Cargo.toml')
    library = a.stem.replace('-', '_')
    macro_manifest = tomllib.loads((a.files / 'rust/exports/Cargo.toml').read_text())
    macro = macro_manifest['package']
    crate = out / a.stem
    prebuilt = crate / 'prebuilt' / a.target
    prebuilt.mkdir(parents=True)
    archive = prebuilt / f'lib{library}.a'
    reduce(a.library, archive, kept(a.manifest))
    shutil.copyfile(a.manifest, prebuilt / f'lib{library}.exports.json')
    copy_text(a.files / 'rust/build.rs', crate / 'build.rs', 'project/rust/build.rs', '// {}')
    copy_text(a.files / 'rust/lib.rs', crate / 'src/lib.rs', 'project/rust/lib.rs', '// {}')
    common(conf, a.root, crate)
    third_party(a, crate)
    shipped = ['/build.rs', '/src/', '/prebuilt/', f'/{NOTICES}']
    shipped += ['/README.md'] if conf['readme'] else []
    shipped += ['/' + pathlib.Path(f).name for f in conf['license_files']]
    package = {
        'name': a.stem, 'version': conf['version'], 'edition': '2024',
        'description': conf['description'], 'license': conf['license'],
        'authors': conf['authors'] or None, 'repository': conf['repository'], 'homepage': conf['homepage'],
        'documentation': conf['documentation'], 'readme': 'README.md' if conf['readme'] else None,
        'keywords': conf['keywords'][:5] or None, 'categories': conf['categories'] or None,
        'links': library, 'build': 'build.rs', 'include': shipped,
    }
    dependency = {'version': f'={macro["version"]}', 'path': f'../{macro["name"]}'}
    write(crate / 'Cargo.toml', toml(HEADER.format(kind='cargo', source='package.toml'),
                                     {'package': package, 'dependencies': {macro['name']: dependency}}))
    # The macro's crate: its source and manifest as project/rust/exports holds them, publishable.
    macro_dir = out / macro['name']
    copy_text(a.files / 'rust/exports/src/lib.rs', macro_dir / 'src/lib.rs', 'project/rust/exports/src/lib.rs', '// {}')
    # The licence and the macro crate's own NOTICE, which Apache-2.0 has travel with the code.
    shutil.copyfile(a.files / 'LICENSE', macro_dir / 'LICENSE')
    shutil.copyfile(a.files / 'rust/exports/NOTICE', macro_dir / 'NOTICE')
    macro_package = {k: v for k, v in macro.items() if k != 'publish'}
    macro_package['include'] = ['/src/', '/LICENSE', '/NOTICE']
    write(macro_dir / 'Cargo.toml', toml(HEADER.format(kind='cargo', source='project/rust/exports/Cargo.toml'),
                                         {'package': macro_package, 'lib': macro_manifest['lib'],
                                          'dependencies': macro_manifest['dependencies']}))
    write(out / 'Cargo.toml', toml(HEADER.format(kind='cargo', source='package.toml'),
                                   {'workspace': {'members': [a.stem, macro['name']], 'resolver': '3'}}))


def prefix(a, conf):
    out = a.dir
    fresh(out, f'{a.libdir}/pkgconfig/{a.stem}.pc')
    name = a.stem.replace('-', '_')
    lib = out / a.libdir
    lib.mkdir(parents=True)
    soname = f'lib{name}.so.{conf["abi"]}'
    strip(a.library, lib / soname, conf, name)
    (lib / f'lib{name}.so').symlink_to(soname)
    if not a.static:
        fail('prefix: --static names no static library')
    reduce(a.static, lib / f'lib{name}.a', kept(a.manifest))
    shutil.copyfile(a.manifest, lib / f'lib{name}.exports.json')
    doc = out / 'share' / 'doc' / a.stem
    doc.mkdir(parents=True)
    common(conf, a.root, doc)
    third_party(a, doc)
    # Relocatable: the prefix is wherever the file is, one level above the library directory.
    up = '/'.join(['..'] * (len(pathlib.PurePosixPath(a.libdir).parts) + 1))
    write(lib / 'pkgconfig' / f'{a.stem}.pc', '\n'.join([
        '# ' + HEADER.format(kind='prefix', source='package.toml'),
        f'prefix=${{pcfiledir}}/{up}', f'libdir=${{prefix}}/{a.libdir}', '',
        f'Name: {a.stem}', f'Description: {conf["description"]}', f'Version: {conf["version"]}',
        f'Libs: -L${{libdir}} -l{name}', 'Libs.private: -ldl -lpthread -lm', '']))


DEP5 = 'https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/'


def dep5_name(spdx):
    """A licence's DEP-5 short name: an exception is written `with <name> exception`."""
    name, _, exception = spdx.partition(' WITH ')
    return f'{name} with {exception.removesuffix("-exception")} exception' if exception else name


def dep5_text(text):
    """Text as a deb822 field's continuation lines: each indented, a blank line as ` .`."""
    lines = [line for line in text.strip('\n').split('\n') if not line.startswith('```')]
    return '\n'.join(f' {line}' if line.strip() else ' .' for line in lines)


def debian(a, conf):
    out = a.dir / 'debian'
    fresh(out, 'control')
    stem, name, major = a.stem, a.stem.replace('-', '_'), conf['abi']
    lib_pkg = f'lib{stem}{"-" if stem[-1].isdigit() else ""}{major}'
    dev_pkg = f'lib{stem}-dev'
    maintainer = conf['maintainer']
    if not maintainer and os.environ.get('DEBFULLNAME') and os.environ.get('DEBEMAIL'):
        maintainer = f'{os.environ["DEBFULLNAME"]} <{os.environ["DEBEMAIL"]}>'
    if not maintainer:
        fail('debian: name the maintainer, `[publish] maintainer = "Name <email>"` in package.toml, '
             'or DEBFULLNAME and DEBEMAIL')
    if not os.environ.get('SOURCE_DATE_EPOCH'):
        fail('debian: SOURCE_DATE_EPOCH is unset; the changelog\'s date is the packages\' date')
    epoch = int(os.environ['SOURCE_DATE_EPOCH'])
    header = '# ' + DEBIAN_HEADER
    homepage = conf['homepage'] or conf['repository']
    long = (f' The library is compiled from its Cinch source by cinch-project. Its exports\n'
            f' manifest, lib{name}.exports.json in {dev_pkg}, lists the\n functions it exports.')
    write(out / 'control', '\n'.join([
        header,
        '# The Cinch compiler is not a Build-Depends until it is a Debian package: debian/rules',
        '# takes it from CINCH_PROJECT and CINCH_STAGE.',
        f'Source: {stem}', 'Section: libs', 'Priority: optional', f'Maintainer: {maintainer}',
        'Build-Depends: debhelper-compat (= 13), python3, python3-tomli-w, llvm, binutils, patchelf',
        'Standards-Version: 4.7.2', *([f'Homepage: {homepage}'] if homepage else []), 'Rules-Requires-Root: no', '',
        f'Package: {lib_pkg}', 'Architecture: any', 'Multi-Arch: same',
        'Depends: ${shlibs:Depends}, ${misc:Depends}',
        f'Description: {conf["description"]}', long, '',
        f'Package: {dev_pkg}', 'Section: libdevel', 'Architecture: any', 'Multi-Arch: same',
        f'Depends: {lib_pkg} (= ${{binary:Version}}), ${{misc:Depends}}',
        f'Description: development files for {lib_pkg}',
        f' The link to lib{name}.so.{major}, the static library, the exports manifest',
        f' and the pkg-config file ({stem}.pc), for building against {lib_pkg}:',
        f' {conf["description"]}.', '']))
    when = time.strftime('%a, %d %b %Y %H:%M:%S +0000', time.gmtime(epoch))
    # The suite is the building host's release (VERSION_CODENAME), as its lintian profile expects.
    suite = next((line.split('=', 1)[1].strip().strip('"') for line in
                  pathlib.Path('/etc/os-release').read_text().splitlines() if line.startswith('VERSION_CODENAME=')), 'unstable')
    write(out / 'changelog', f'{stem} ({conf["version"]}) {suite}; urgency=medium\n\n'
          f'  * {stem} {conf["version"]}, built from its Cinch source by cinch-project.\n\n'
          f' -- {maintainer}  {when}\n')
    notices = (a.files / 'publish' / NOTICES).read_text()
    sections = {}
    for chunk in notices.split('\n## ')[1:]:
        heading, _, body = chunk.partition('\n')
        sections[heading] = body
    ids = list(dict.fromkeys(i.strip() for i in conf['license'].split(' AND ')))
    paragraphs = []
    for spdx in ids:
        apache = 'On Debian systems, the full text of the Apache License, Version 2.0, is in\n/usr/share/common-licenses/Apache-2.0.'
        if spdx == 'Apache-2.0':
            text = apache
        elif spdx == 'Apache-2.0 WITH LLVM-exception':
            # Apache-2.0 by reference, as Debian policy asks, and the exception's own text.
            body = next(body for heading, body in sections.items() if heading.startswith(spdx))
            mark = '---- LLVM Exceptions to the Apache 2.0 License ----'
            if mark not in body:
                fail(f'debian: {NOTICES} has no "{mark}" in its {spdx} section')
            text = apache + '\n\n' + mark + body.split(mark, 1)[1]
        else:
            found = [body for heading, body in sections.items() if heading.split(' (')[0].split(';')[0] == spdx]
            if not found:
                fail(f'debian: {NOTICES} has no section for {spdx}')
            text = found[0]
        paragraphs.append(f'License: {dep5_name(spdx)}\n{dep5_text(text)}')
    authors = ', '.join(conf['authors']) or maintainer
    year = time.gmtime(epoch).tm_year
    write(out / 'copyright', '\n'.join([
        header, f'Format: {DEP5}', f'Upstream-Name: {stem}', *([f'Source: {conf["repository"]}'] if conf['repository'] else []),
        f'License: {" and ".join(dep5_name(i) for i in ids)}',
        'Comment: The shared library holds the library\'s own code and what every library',
        ' cinch-project builds links besides: Cinch\'s runtime and standard library,',
        f' Rust\'s standard library and compiler-rt\'s builtins. {NOTICES},',
        ' installed beside this file, names each component and the licence it is',
        ' redistributed under.', '',
        'Files: *', f'Copyright: {year} {authors}', f'License: {dep5_name(conf["own_license"])}', '',
        '\n\n'.join(paragraphs), '']))
    doc = f'debian/tmp/usr/share/doc/{stem}'
    shipped = [f'{doc}/{pathlib.Path(f).name}' for f in conf['notices']]
    write(out / f'{lib_pkg}.install', f'{header}\nusr/lib/*/lib{name}.so.*\n')
    write(out / f'{dev_pkg}.install', '\n'.join([header, f'usr/lib/*/lib{name}.so', f'usr/lib/*/lib{name}.a',
                                                  f'usr/lib/*/lib{name}.exports.json', f'usr/lib/*/pkgconfig/{stem}.pc', '']))
    write(out / f'{lib_pkg}.docs', '\n'.join([header, *shipped, f'{doc}/{NOTICES}',
                                                *([f'{doc}/README.md'] if conf['readme'] else []), '']))
    # The licence's own text is in debian/copyright (common-licenses for Apache-2.0), so the
    # prefix's copy of the licence file is left out on purpose.
    licence = [f'usr/share/doc/{stem}/{pathlib.Path(f).name}' for f in conf['license_files'] if f not in conf['notices']]
    write(out / 'not-installed', '\n'.join([header, *licence, '']))
    write(out / 'cinch.mk', '\n'.join([header, f'CINCH_ENTRY := {stem}.cinch', f'CINCH_STEM := {stem}',
                                       f'CINCH_LIB_PACKAGE := {lib_pkg}', '']))
    write(out / 'source' / 'format', '3.0 (native)\n')
    rules = (a.files / 'publish' / 'debian' / 'rules').read_text()
    shebang, _, rest = rules.partition('\n')
    write(out / 'rules', f'{shebang}\n# {COPIED.format(source="project/publish/debian/rules")}\n{rest}')
    (out / 'rules').chmod(0o755)


def main():
    ap = argparse.ArgumentParser(description=__doc__.split('\n\n')[0])
    ap.add_argument('kind', choices=('pypi', 'cargo', 'prefix', 'debian'))
    ap.add_argument('dir', type=pathlib.Path)
    for flag in ('root', 'files'):
        ap.add_argument(f'--{flag}', type=pathlib.Path, required=True)
    for flag in ('library', 'manifest', 'static'):
        ap.add_argument(f'--{flag}', type=pathlib.Path)
    ap.add_argument('--stem', required=True)
    ap.add_argument('--target')
    ap.add_argument('--libdir', default='lib', help='prefix: the libraries\' directory under DIR (default lib)')
    a = ap.parse_args()
    if a.kind != 'debian' and not (a.library and a.manifest and a.target):
        fail(f'{a.kind}: --library, --manifest and --target are required')
    a.dir = a.dir.absolute()
    conf = config(a.root)
    if a.kind not in ('prefix', 'debian'):
        reproducible()
    {'pypi': pypi, 'cargo': cargo, 'prefix': prefix, 'debian': debian}[a.kind](a, conf)
    print(f'publish: {a.kind}: {a.dir}', flush=True)


if __name__ == '__main__':
    main()
