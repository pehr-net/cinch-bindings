"""Pack a Cinch library as a wheel: run by cinch-project (`--route python`), not imported.

    python3 -I wheel.py OUT_DIR NAME VERSION PLATFORM LOADER LIBRARY MANIFEST

Writes OUT_DIR/NAME-VERSION-py3-none-PLATFORM.whl holding the package NAME: LOADER as its
`__init__.py` (cinch_library.py, the same file in every wheel), LIBRARY (the shared library)
and MANIFEST as `exports.json`, with the dist-info a wheel carries (PEP 427, PEP 376's
RECORD). The tag is `py3-none`: the library is called through ctypes, so it does not depend
on Python's ABI, only on the platform. The wheel is built with Python's own zipfile, hashlib
and base64, since the tools that pack a wheel from a directory (`wheel pack`, a PEP 517
backend under `pip wheel`) are not among the packages the build hosts carry; `wheel pack`
replaces this file where they are.
"""

import base64
import hashlib
import pathlib
import sys
import zipfile


def record_line(name, data):
    digest = base64.urlsafe_b64encode(hashlib.sha256(data).digest()).rstrip(b'=').decode()
    return f'{name},sha256={digest},{len(data)}'


def main():
    out, name, version, platform, loader, library, manifest = sys.argv[1:]
    library = pathlib.Path(library)
    dist_info = f'{name}-{version}.dist-info'
    files = {
        f'{name}/__init__.py': pathlib.Path(loader).read_bytes(),
        f'{name}/{library.name}': library.read_bytes(),
        f'{name}/exports.json': pathlib.Path(manifest).read_bytes(),
        f'{dist_info}/METADATA': (f'Metadata-Version: 2.1\nName: {name}\nVersion: {version}\n'
                                  'Summary: A Cinch library, built by cinch-project\n').encode(),
        f'{dist_info}/WHEEL': ('Wheel-Version: 1.0\nGenerator: cinch-project\nRoot-Is-Purelib: false\n'
                               f'Tag: py3-none-{platform}\n').encode(),
    }
    record = [record_line(n, d) for n, d in files.items()] + [f'{dist_info}/RECORD,,']
    files[f'{dist_info}/RECORD'] = ('\n'.join(record) + '\n').encode()
    wheel = pathlib.Path(out) / f'{name}-{version}-py3-none-{platform}.whl'
    wheel.parent.mkdir(parents=True, exist_ok=True)
    partial = wheel.with_suffix('.partial')
    with zipfile.ZipFile(partial, 'w', zipfile.ZIP_DEFLATED) as z:
        for n, d in files.items():
            info = zipfile.ZipInfo(n, date_time=(1980, 1, 1, 0, 0, 0))
            info.external_attr = (0o755 if n.endswith('.so') else 0o644) << 16
            info.compress_type = zipfile.ZIP_DEFLATED
            z.writestr(info, d)
    partial.replace(wheel)
    print(wheel)


if __name__ == '__main__':
    main()
