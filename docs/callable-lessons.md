# What went wrong making libraries callable

Each entry was met making a library callable from Rust and Python (docs/callable.md): what was
seen, why, and the fix. `lint` names the rule of [project/cases/lint.py](../project/cases/lint.py)
that finds it before a build. Where the fault was ours, the entry says what changed.

## In the exports module

| lint | What was seen | Why | Fix | Met in |
| --- | --- | --- | --- | --- |
| `symbol` | Stage 3: "reserved foreign export symbol", with no word on what is reserved | the C symbol starts with `cinch_`, `cinch.` or `llvm.`, which the compiler keeps for itself | start it with the library's own letters; callers see the Cinch name in any case | cinch-arrow; again in cinch-ml-dsa, found by reading |
| `lent-out` | clang: "defined with type 'ptr' but expected 'i64'" | Stage 3 mistypes a `RawPtr` given to an imported function that has an effect | `lent-out b (lent-at out) cap`; `route/lent` now takes an address, so the old form no longer type-checks | cinch-compression, cinch-arrow |
| `import` | Stage 3 refuses the exports module's import | `import m (T (..))`: the `(..)` form belongs to exports | name the type and each constructor | cinch-compression |
| `negate` | Stage 3 refuses `0 - code e` | the module's `-` is not plain machine subtraction | `wrapping-sub-i64 0 (code e)` | cinch-compression; again in cinch-ml-dsa, found by reading |
| none | Stage 3 refuses to pass a decoder's result on as `Result E Bytes` | the decoder's own type says more, "at most `limit` bytes", and a refinement inside `Result` is not dropped by itself | take the result apart and build it again: `Err e -> Err e`, `Ok b -> Ok b` | cinch-compression |

## In the cases

| lint | What was seen | Why | Fix | Met in |
| --- | --- | --- | --- | --- |
| `name` | none of the LZ4 and bzip2 cases could find its function | callers see the Cinch name; the cases used the C symbol's | rename the Cinch function, importing your own function of that name under another: `lz4-block-compress as block-packed` | cinch-compression, found before a run |
| `form`, `arguments` | cases that name their bytes under `input` | the form changed: every argument now stands in `args`, in the caller's order | rewrite them as `check.py` says | cinch-ml-dsa, cinch-flatbuffers |
| `uncovered` | functions no case called | the cases named them wrongly, so nothing noticed | a case for each, or the reason beside `cases` | cinch-compression |
| `files` | an input no case uses | a case was renamed and its old file left | remove it | cinch-flatbuffers |

## In the packages

| lint | What was seen | Why | Fix | Met in |
| --- | --- | --- | --- | --- |
| `notice` | packages without bzip2's licence, whose source part of the library follows | `notices` listed only the library's own NOTICE | list each licence file your tree carries for code you ship | cinch-compression |
| none | packages without the licences of the other Cinch libraries compiled in | nothing gathered them | ours: `CINCH_PACKAGE_CREDITS`, whose files `publish.py` adds to both packages | cinch-arrow, which holds cinch-flatbuffers |
| none | the crate had no leak check, and could not read a `Bytes` result | the library was cut down to what its exports reach, and those functions are reached only from Rust | ours: `publish.py` keeps every function the loaders call | cinch-compression |
| none | a changed crate gave the old crate's answers | `cargo package` gives every file one fixed date, so cargo saw nothing newer and used its earlier build | give the unpacked sources today's date before building against them | cinch-compression |

## In the design

- a. **A refusal returned as a number is easy to ignore.** A caller of `verify` who does not look
  at the result accepts every signature. Return refusals so that Python raises and Rust gives
  `Err` ([gaps.md](gaps.md), g12).
- b. **An answer over four times its input is computed twice** (g11). Have a case for it, and tell
  the users of a function where it is usual.
- c. **Another library's test can disagree with yours and be wrong.** python-snappy accepts an
  empty framed stream; the format does not. Say in the cases where you follow the format.
- d. **Lent memory belongs to the caller again when the call returns.** Copy it in (`lent-bytes`)
  or finish with it first.
