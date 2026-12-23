# cinch-bindings

The Cinch Bindings: the build and compiler glue that lets Rust and Python call a library
written in [Cinch](https://github.com/iand675/cinch), lets a Cinch program call any crate or
PyPI package, and lays a Cinch library out as a wheel and a crate. Its mechanisms are the
routes, and its program is `cinch-project`, a driver on Stage 3, Cinch's self-hosted compiler.

**An independent work, owned by Pehr Anderson, in deference to the upstream authors.** It is
not affiliated with or endorsed by the Cinch project. Cinch is its authors'; the compiler
changes these routes need are kept in the
[Cinch Patch Series](https://github.com/pehr-net/cinch-patch-series),
offered to them only when Pehr decides.

## Part of the Cinch projects

This is one of our three Cinch projects: the Cinch Ports, the Cinch Bindings and the Cinch Patch
Series. Each has a page on the fork's
[`pehr/projects` branch](https://github.com/pehr-net/cinch/tree/pehr/projects), their public
face; the private runner's README
holds the table of all three.

## What it holds

| Path | What it is |
| --- | --- |
| `project/` | `cinch-project`: builds a program, a library (`--lib`) or a route's package (`--route rust\|python`) on Stage 3, lets a program call Rust crates and Python packages (`--route crates\|pypi`, `project/route/`), lays a library out for PyPI and crates.io (`--make-pypi`, `--make-cargo`, `project/publish/`), and describes a package as Cinch declarations (`describe`, `project/describe/`). [project/README.md](project/README.md) says what each gives a caller |
| `routes/` | The routes' checks: `calls.cinch` (one call of each kind, checked, then timed), `default.cinch` (no manifest of its own), `types.cinch` (every type each way), `refused/` (shapes that must fail, each with its message), `exports/` (a library called from Rust and Python, both printing the same answers), `describe/` (declarations taken word for word from describe's pages); `crates/` is the crates manifest they build from |
| `bench/embed-rust/`, `bench/embed-python.py`, `bench/embed.py` | Rust and Python calling a Cinch library through the `rust` and `python` routes, each timing it against its own library in its own process |
| `bench/publish-consumer/` | A crates.io user of a Cinch library, built against the packed `.crate` files with no Cinch compiler in its environment |
| `docs/cross-language.md` | The routes: what each is for, how it is built, and why that way |
| `docs/route-types.md` | Every type each route passes, each way, with what the other side receives |
| `ship.json` | What of this repository goes to the VM |

**Its checks run on a port.** The routes and benches use cinch-arrow as their sample library
(`cinch-arrow.cinch`, its `Cargo.toml` and `package.toml`) and its `competitors/` crate as the
Rust they call, so a build lays this repository's files over the port's
(the private runner's notes). A path held by both is refused.

## Running it

Cinch runs only on the VMs the private runner builds, never on the workstation. From
the private runner's checkout, with this repository, cinch-arrow and cinch-patch-series beside it:

```bash
python3 infra/stage3.py build --patched --stack girdwood     # this lane's patched Stage 3, once
python3 infra/stage3.py routes --patched --stack girdwood    # calls, default, types, refused, exports
python3 infra/stage3.py embed --patched --stack girdwood     # Rust and Python call cinch-arrow
python3 infra/stage3.py package --patched --stack girdwood   # the wheel and the crate, installed and called
python3 infra/stage3.py describe --check --stack girdwood    # the sample pages, then routes/describe built from them
python3 infra/stage3.py describe crates:NAME@V pypi:NAME@V   # a package's page, into scratch/describe/
python3 infra/stage3.py program ENTRY --route imports --run  # any program, through the driver
python3 infra/lock.py --crate routes/crates                  # after changing a manifest here
```

`--stage3-lane main` builds with the main checkout's patched Stage 3, read only, so a workspace
that changes no patch needs no Stage 3 build of its own.

## Licence

Copyright 2026 Pehr Anderson. Apache-2.0 ([LICENSE](LICENSE)), for the whole repository. Cinch
is licensed Apache-2.0 WITH LLVM-exception since main `65ea4eeaa` (2026-12-21), which covers
the `cinch-bootstrap` crate the driver builds on; the driver's own crate licence is still to
choose (`project/Cargo.toml`).

## Where it lives

`origin` is `https://github.com/pehr-net/cinch-bindings.git`, on our own Forgejo: the
authoritative archive. It goes public on github.com/pehr-net only when Pehr says it is ready for
feedback (2026-12-23); until then nothing of it is public.
