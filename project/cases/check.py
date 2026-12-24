#!/usr/bin/env python3
"""A library's route cases from Python (cinch-ports docs/callable.md, b3): the same file for every
library, run by the porting kit's exports step as `check.py MODULE CASES`. MODULE is the
library's wheel, installed; CASES is the port's case directory, whose cases.json lists each case:
`export` called with the bytes of the file `input` and then the integers `args`, giving output
of `output_len` bytes with SHA-256 `output_sha256`, or refused with code `error`.

Prints one line per case, `name ok LENGTH SHA256` or `name refused CODE`; project/cases/check.rs
prints the same lines from Rust, and the kit compares the two.

Exit status: 0 every case gave its answer; 1 one did not.
"""

import hashlib
import importlib
import json
import pathlib
import sys


def main():
    module, cases = importlib.import_module(sys.argv[1]), pathlib.Path(sys.argv[2])
    wrong = False
    for case in json.loads((cases / 'cases.json').read_text())['cases']:
        call = getattr(module, case['export'])
        data = (cases / case['input']).read_bytes()
        try:
            out = call(data, *case['args'])
            got = f'ok {len(out)} {hashlib.sha256(out).hexdigest()}'
        except module.CinchError as e:
            got = f'refused {e.code}'
        want = (f"refused {case['error']}" if 'error' in case
                else f"ok {case['output_len']} {case['output_sha256']}")
        print(f"{case['name']} {got}")
        if got != want:
            print(f"check.py: {case['name']} gave {got}, not {want}", file=sys.stderr)
            wrong = True
    return 1 if wrong else 0


if __name__ == '__main__':
    sys.exit(main())
