#!/usr/bin/env python3
"""A library's route cases from Python (cinch-ports docs/callable.md, b3): the same file for every
library, run by the porting kit's `exports` step as `check.py MODULE CASES`. MODULE is the
library's wheel, installed; CASES is the port's case directory, whose cases.json holds `cases`,
a list. Each case is

    name        its own, `PART/...` where the port holds several libraries
    export      the function called, as Python names it (`zlib_decompress`)
    args        its arguments in the order a caller gives them: {"file": NAME}, the bytes of that
                file in CASES; {"hex": "00ff"}, those bytes; or an integer, true or false

and one answer: `output_len` and `output_sha256` for an export that gives bytes, `returns` for
one that gives a number (true and false are 1 and 0), `"accepted": true` for one that only accepts
or refuses, or `error`, the code it is refused with.

Prints one line per case, `NAME bytes LENGTH SHA256`, `NAME returns N`,
`NAME accepted` or `NAME refused CODE`;
project/cases/check.rs prints the same lines from Rust, and the kit compares the two.

Exit status: 0 every case gave its answer; 1 one did not.
"""

import hashlib
import importlib
import json
import pathlib
import sys


def given(cases, arg):
    if not isinstance(arg, dict):
        return arg
    return (cases / arg['file']).read_bytes() if 'file' in arg else bytes.fromhex(arg['hex'])


def main():
    module, cases = importlib.import_module(sys.argv[1]), pathlib.Path(sys.argv[2])
    wrong = False
    for case in json.loads((cases / 'cases.json').read_text())['cases']:
        try:
            out = getattr(module, case['export'])(*(given(cases, a) for a in case['args']))
            got = (f'bytes {len(out)} {hashlib.sha256(out).hexdigest()}' if isinstance(out, bytes)
                   else 'accepted' if out is None else f'returns {int(out)}')
        except module.CinchError as e:
            got = f'refused {e.code}'
        want = (f"refused {case['error']}" if 'error' in case
                else 'accepted' if case.get('accepted')
                else f"returns {int(case['returns'])}" if 'returns' in case
                else f"bytes {case['output_len']} {case['output_sha256']}")
        print(f"{case['name']} {got}")
        if got != want:
            print(f"check.py: {case['name']} gave {got}, not {want}", file=sys.stderr)
            wrong = True
    return 1 if wrong else 0


if __name__ == '__main__':
    sys.exit(main())
