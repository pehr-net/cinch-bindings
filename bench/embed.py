#!/usr/bin/env python3
"""Run the Rust and Python benches that call cinch-arrow as a library, and report medians.

The reverse of compare.py: there a Cinch program calls arrow-rs and pyarrow; here a Rust
program (bench/embed-rust, through the cinch-arrow crate) and a Python one (embed-python.py,
through the cinch_arrow wheel) each call cinch-arrow, built by `cinch-project --route`, and
time it against their own library in their own process, around one call that maps a file,
reads its table and sums every column. This writes run-bench.py's int64 file and one per narrower type, runs every
caller on each, drops the first round as warm-up, and prints each library's median beside
cinch-arrow's in the same process, and its ratio to it. Every sum must agree, across
callers too, or the run fails.

Reconnaissance, as run-bench.py's figures are: one machine, one shape of data.

Usage: embed.py WORK_DIR CALLER=ARGV... ; each CALLER is a name and a command line,
comma-separated, to which the file's path is appended, e.g.
  rust=/path/embed  python=/venv/bin/python,-I,bench/embed-python.py
The files are written under WORK_DIR and removed when the run ends.
"""

import importlib.util
import statistics
import subprocess
import sys
from pathlib import Path


def bench_module():
    spec = importlib.util.spec_from_file_location("run_bench", Path(__file__).with_name("run-bench.py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def run(argv, path):
    """Medians in ms per library, in the order the caller printed them, and the one sum."""
    out = subprocess.run([*argv, str(path)], capture_output=True, text=True, check=False)
    if out.returncode:
        sys.exit(f"{argv[0]} exited {out.returncode}: {out.stderr.strip()[-400:]}")
    rows = [line.split() for line in out.stdout.split("\n") if line]
    names = list(dict.fromkeys(name for name, _, _ in rows))
    times, sums = {n: [] for n in names}, {int(total) for _, _, total in rows}
    for i, (name, ns, _) in enumerate(rows):
        if i >= len(names):  # the first round warms up
            times[name].append(int(ns) / 1e6)
    if len(sums) != 1:
        sys.exit(f"the libraries disagree on {path.name}: {out.stdout}")
    return {n: statistics.median(t) for n, t in times.items()}, sums.pop()


def main():
    work = Path(sys.argv[1])
    callers = [arg.split("=", 1) for arg in sys.argv[2:]]
    work.mkdir(parents=True, exist_ok=True)
    bench = bench_module()
    print(f"{'file':8} {'caller':12} {'library':12} {'median ms':>10} {'x cinch-arrow':>14}  sum")
    for kind in ["int64", *bench.NARROW]:
        path = work / f"embed-{kind}.arrow"
        totals = set()
        try:
            bench.write_file(path, kind)
            for caller, argv in callers:
                medians, total = run(argv.split(","), path)
                totals.add(total)
                for name, ms in medians.items():
                    ratio = ms / medians["cinch-arrow"]
                    print(f"{kind:8} {caller:12} {name:12} {ms:10.2f} {ratio:14.2f}  {total}", flush=True)
        finally:
            path.unlink(missing_ok=True)
        if len(totals) != 1:
            sys.exit(f"the callers disagree on {kind}: {sorted(totals)}")


if __name__ == "__main__":
    main()
