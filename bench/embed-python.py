#!/usr/bin/env python3
"""cinch-arrow timed from Python, against pyarrow, in one process on one clock.

    embed-python.py LIBRARY PATH

Loads LIBRARY, the Cinch library `cinch-project --lib shared` builds from
cinch-arrow.cinch, with the standard library's ctypes, and times its `cmp_cinch_arrow_sum`
against what a pyarrow user writes for the same workload (competitors/src/lib.rs keeps
the same code for the Cinch-side comparison): each around one call that maps the Arrow
IPC file at PATH, reads its table in place and sums every integer column, nulls as zero.
Both are timed by time.monotonic_ns, the monotonic clock. Eight rounds, the two
interleaved in each; prints one line per library per round: name, nanoseconds, sum.
bench/embed.py drops the first round and takes medians.

Exit status: 0 done, 1 the two sums differ, 64 a bad command line.
"""

import ctypes
import sys
import time

import pyarrow as pa
import pyarrow.compute as pc
import pyarrow.ipc as ipc

ROUNDS = 8
WRAP = 1 << 64


def pyarrow_sum(path):
    with pa.memory_map(path) as source:
        table = ipc.open_file(source).read_all()
        total = sum(pc.sum(col).as_py() or 0 for col in table.columns)
    # Python's int is exact; the contract wraps, as Cinch's I64 does.
    total %= WRAP
    return total - WRAP if total >= WRAP // 2 else total


def main():
    if len(sys.argv) != 3:
        print(__doc__.split("\n\n")[1].strip(), file=sys.stderr)
        sys.exit(64)
    library, path = sys.argv[1], sys.argv[2]
    cmp_cinch_arrow_sum = ctypes.CDLL(library).cmp_cinch_arrow_sum
    cmp_cinch_arrow_sum.argtypes = [ctypes.c_char_p, ctypes.c_int64]
    cmp_cinch_arrow_sum.restype = ctypes.c_int64
    raw = path.encode()
    sides = [("cinch-arrow", lambda: cmp_cinch_arrow_sum(raw, len(raw))), ("pyarrow", lambda: pyarrow_sum(path))]
    for _ in range(ROUNDS):
        sums = []
        for name, call in sides:
            t0 = time.monotonic_ns()
            s = call()
            t1 = time.monotonic_ns()
            print(f"{name} {t1 - t0} {s}", flush=True)
            sums.append(s)
        if len(set(sums)) != 1:
            print(f"embed-python: the libraries differ: {sums}", file=sys.stderr)
            sys.exit(1)


if __name__ == "__main__":
    main()
