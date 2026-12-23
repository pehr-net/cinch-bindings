"""Fetch what cinch-describe reads, in the VM's fetch sandbox, running nothing fetched.

    python3 -I fetch.py DIR SPEC...

SPEC is `crates:NAME[@VERSION]` or `pypi:NAME[@VERSION]`. For each, prints one line,
`from SPEC PATH`, PATH being what to hand cinch-describe as `--from`, or `-` when nothing
needed fetching:

- crates: docs.rs's rustdoc JSON (`https://docs.rs/crate/NAME/VERSION/json`, zstd), as
  DIR/crates/NAME-VERSION.json.zst, VERSION `latest` when none is named.
- pypi: nothing for a module of Python's standard library or one installed on the host (apt's,
  our builds' rule); otherwise the release's wheel from PyPI, its sha256 checked against
  PyPI's, unpacked by zipfile into DIR/pypi/NAME-VERSION/, with typeshed's `types-NAME` stubs
  beside it when PyPI has them. A pure wheel (`py3-none-any`) is preferred, then one for this
  host's CPython. An sdist is never taken: building one runs its code.

Everything under DIR is a cache: each fetch replaces what it names, and nothing reads it but
cinch-describe."""
import hashlib
import importlib.util
import io
import json
import pathlib
import re
import shutil
import sys
import sysconfig
import urllib.error
import urllib.parse
import urllib.request
import zipfile

AGENT = {'User-Agent': 'cinch-describe'}
# A rustdoc JSON or a wheel larger than this is refused rather than read.
LIMIT = 256 << 20
NAME = re.compile(r'[A-Za-z0-9][A-Za-z0-9._-]*')


def get(url):
    with urllib.request.urlopen(urllib.request.Request(url, headers=AGENT), timeout=120) as r:
        body = r.read(LIMIT + 1)
    if len(body) > LIMIT:
        sys.exit(f'{url}: over {LIMIT >> 20} MB')
    return body


def crate(top, name, version):
    body = get(f'https://docs.rs/crate/{urllib.parse.quote(name)}/{urllib.parse.quote(version)}/json')
    if body[:4] != b'\x28\xb5\x2f\xfd':
        sys.exit(f'crates:{name}@{version}: docs.rs did not send zstd ({body[:40]!r})')
    out = top / 'crates' / f'{name}-{version}.json.zst'
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_bytes(body)
    return out


def rank(py, abi, plat):
    """How well a wheel's tag fits this host: 0 pure Python, 1 this CPython's own ABI, 2 the
    stable ABI; None when it does not install here."""
    minor, arch = sys.version_info.minor, sysconfig.get_platform().split('-')[-1]
    if (py, abi, plat) in (('py3', 'none', 'any'), ('py2.py3', 'none', 'any')):
        return 0
    if not (plat == f'linux_{arch}' or (plat.startswith(('manylinux', 'musllinux')) and plat.endswith(f'_{arch}'))):
        return None
    if py == f'cp3{minor}' and abi == f'cp3{minor}':
        return 1
    if abi == 'abi3' and py.startswith('cp3') and py[3:].isdigit() and int(py[3:]) <= minor:
        return 2
    return None


def wheel(name, version):
    """(version, url, sha256) of the release's best wheel for this host, or None when PyPI has
    no such project."""
    quoted = urllib.parse.quote(name) + (f'/{urllib.parse.quote(version)}' if version else '')
    try:
        meta = json.loads(get(f'https://pypi.org/pypi/{quoted}/json'))
    except urllib.error.HTTPError as e:
        if e.code == 404:
            return None
        raise
    best = None
    for f in meta['urls']:
        if f['packagetype'] != 'bdist_wheel' or f.get('yanked'):
            continue
        py, abi, plats = f['filename'][:-4].split('-')[-3:]
        for plat in plats.split('.'):
            r = rank(py, abi, plat)
            if r is not None and (best is None or r < best[0]):
                best = (r, f)
    if best is None:
        sys.exit(f'pypi:{name}: release {meta["info"]["version"]} has no wheel for this host (an sdist is never built)')
    return meta['info']['version'], best[1]['url'], best[1]['digests']['sha256']


def unpack(url, sha256, into):
    body = get(url)
    if hashlib.sha256(body).hexdigest() != sha256:
        sys.exit(f'{url}: sha256 differs from PyPI\'s')
    with zipfile.ZipFile(io.BytesIO(body)) as z:
        for member in z.namelist():
            p = pathlib.PurePosixPath(member)
            if p.is_absolute() or '..' in p.parts:
                sys.exit(f'{url}: member {member!r} leaves the wheel')
        z.extractall(into)


def pypi(top, name, version):
    base = name.split('.')[0]
    if base in sys.stdlib_module_names or (version is None and importlib.util.find_spec(base) is not None):
        return '-'
    found = wheel(name, version)
    if found is None:
        sys.exit(f'pypi:{name}: no such project on PyPI')
    version, url, sha = found
    out = top / 'pypi' / f'{name}-{version}'
    shutil.rmtree(out, ignore_errors=True)
    out.mkdir(parents=True)
    unpack(url, sha, out)
    stubs = wheel(f'types-{name}', None)
    if stubs:
        unpack(stubs[1], stubs[2], out)
    return out


def main():
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    top = pathlib.Path(sys.argv[1])
    for spec in sys.argv[2:]:
        registry, _, rest = spec.partition(':')
        name, _, version = rest.partition('@')
        if registry not in ('crates', 'pypi') or not NAME.fullmatch(name) or (version and not NAME.fullmatch(version)):
            sys.exit(f'{spec}: not crates:NAME[@VERSION] or pypi:NAME[@VERSION]')
        path = crate(top, name, version or 'latest') if registry == 'crates' else pypi(top, name, version or None)
        print(f'from {spec} {path}', flush=True)


if __name__ == '__main__':
    main()
