# What went wrong making libraries callable

Each entry was met making a library callable from Rust and Python ([callable.md](callable.md)):
what was seen, why, and the fix. `lint` names the rule of
[project/cases/lint.py](../project/cases/lint.py) that finds it before a build. "By reading"
means that nobody has yet seen it fail. Compilers were plain Stage 3 at dd48b4847.

A build stops at its first fault, so the first library here, cinch-compression, needed six runs
to find six. That is why the check exists.

## In the exports module

| lint | What was seen | Why | Fix | Met in |
| --- | --- | --- | --- | --- |
| `import` | "the parser cannot model this declaration", then "unknown name" for every name in that import | `import m (T (..), f)`: the `(..)` form belongs to exports | name the type and each constructor: `import m (T, A, B, f)` | cinch-compression |
| `negate` | "no instance for Sub I64" at `0 - code e` | no instance of `Sub` for I64 is in scope | `wrapping-sub-i64 0 (code e)`, from data/machine | cinch-compression; cinch-ml-dsa, by reading |
| `lent-out` | clang: "defined with type 'ptr' but expected 'i64'" | Stage 3 mistypes a `RawPtr` given to an imported function that has an effect; a pure one, or one of the same module, is right | `lent-out b (lent-at out) cap`. Ours: `route/lent` takes the address | cinch-compression |
| `symbol` | "reserved foreign export symbol", with no word on what is reserved | the C symbol starts with `cinch_`, `cinch.` or `llvm.` | start it with the library's own letters; callers never see it | cinch-arrow; cinch-ml-dsa, by reading |
| `reserved` | "the parser cannot model this declaration", at the function's first line, with no word named | a parameter was named `signature`, one of Cinch's own words. With another name it builds and passes | another name: `sig`. The words are in Cinch's reference, chapter 2 | cinch-ml-dsa |
| none | "a foreign export's type must match its defined function" | an accept-or-refuse function whose export line said plain `I64` | write `{ status: I64 \| status <= 0 }` in both places | cinch-protobuf |
| none | the build stops because it cannot read an export's parameter names | Python and Rust take the names from the function's first equation | define the function in the file that exports it, at the start of a line, with a plain name for each parameter | by reading; the rule has not been built yet |
| none | the build refuses a length that is not 64 bits wide | the loaders pass lengths as 64 bits | `I64` for every length and for `cap` | by reading; the rule has not been built yet |
| `name` | none of the LZ4 and bzip2 cases named a function that exists | callers see the Cinch name, and the cases used the symbol's | give the Cinch function the name callers should type | cinch-compression, by reading |
| none | the wrapper and the function it wraps have one name; so do functions of two codecs | both are in scope in the exports module | import yours under another: `lz4-block-compress as block-packed` | cinch-compression, by reading |
| none | "`in` has no matching implicit `let` block" | a `let` value of several lines went on at or left of the column of the name it binds | indent it past the name, or give the value a function of its own | cinch-flatbuffers |
| none | a refusal written as a bare positive number, `Err _ -> 13` | the code for a refusal is negative, which `refused 13` makes. Found by eye before a build, so what the compiler says is not known, and `lint.py` says nothing | `refused 13` | cinch-flatbuffers |
| none | a recursive function is refused | Cinch wants to know that it ends | `#[decreases(...)]`, or `#[diverges]` where you make no claim | a test program of cinch-flatbuffers |

## In the cases

| lint | What was seen | Why | Fix | Met in |
| --- | --- | --- | --- | --- |
| `form` | cases with their bytes under `input` | the form changed: every argument stands in `args`, in the caller's order | rewrite them as `check.py` says | cinch-ml-dsa, cinch-flatbuffers |
| `uncovered` | functions no case called | the cases had their names wrong | a case for each, or the reason beside `cases` | cinch-compression |
| `unused` | an input no case uses | not known | remove it, or write its case | cinch-flatbuffers |
| none | a "damaged" file that was still valid: its last byte cut off | the format does not need that byte | check each damaged input with another implementation, and that it is refused | cinch-flatbuffers |
| none | another library disagrees, and neither is broken: Python's bz2 gives nothing for empty input, python-snappy accepts an empty framed stream | each chose where the format says otherwise or says nothing | follow the format, and say so in the cases | cinch-compression |

## In the caller's program

| What was seen | Why | Fix |
| --- | --- | --- |
| a Python caller passed a file's name, and its letters were read as the contents | a `str` was taken for its UTF-8 bytes | Python now refuses a `str` or a path for bytes. Name a parameter that takes text `text` or `name`, or end it so, and one that takes a file's path `path` |

## On the caller's stack

A program of ours hides both of these: it runs on 1 GiB of stack that the runtime reserves, whatever
`ulimit -s` says. `CINCH_STACK_SIZE=2M` gives it what a thread of Rust's has, and running out is exit 73. So
run the conformance program that way, on an input of millions of the format's smallest items.

| What was seen | Why | Fix | Met in |
| --- | --- | --- | --- |
| 12 KB of the smallest fields ended a process with 2 MiB of stack, in a loop whose every call to itself was a last call | it had five such calls, alike but for the last argument, and they were compiled into one of a partly applied function, called through a helper: 352 bytes of stack a field. When that happens is not known. Small loops of the same form, with five calls, a nested call, a precondition and nine parameters, run in 256 KiB | choose what differs first, `let next = case ... in`, and make one last call. 8 MiB of input then passes | cinch-protobuf |
| `list/append` of 200,000 elements needs between 8 and 16 MiB | it calls itself for each element, about 48 bytes each | build the list newest first, and turn it round in a loop | cinch-protobuf; a test program |

Reading the source does not find the first one, nor does looking for functions that call themselves,
since the call goes through the helper. The run above does, and so does a backtrace.

The library itself is held to it by a long route case: an export that reads or writes a sequence has one of
about a million bytes of the format's smallest items, answered by another implementation (cinch-ports'
README, x2). The `exports` step runs it on 2 MiB.

## In the packages

| lint | What was seen | Why | Fix | Met in |
| --- | --- | --- | --- | --- |
| `notice` | the manifest did not mention bzip2's licence, though part of the library follows its source | `license` and `notices` had only the library's own | add it to both: `Apache-2.0 AND bzip2-1.0.6`, and its text | cinch-compression, by reading |
| none | a NOTICE saying "from the format's description" of code that follows two libraries | nobody compared it with the modules | read it against the comment at the top of each module | cinch-compression, by reading |

## In our tools

All but the last were seen in cinch-compression's runs, and the second in cinch-arrow's too; the last was
found by reading.

| What was seen | Why | What changed |
| --- | --- | --- |
| "missing source module or checked interface: route/lent" | `cinch-project` offered `route/` only to programs that call Rust or Python | a library's build finds it too. If you still see it, your `cinch-project` is older than the `project/` beside it: build it again |
| the first build of a library stops at a memory limit of 3 GB, after "built (link skipped)" | that build also compiles the standard library for a shared library. Measured with a library of one tiny function: 434 of its 444 seconds, and one process of 2.5 GB beside the driver's 1 GB. The next build took 7 seconds. cinch-ml-dsa's was killed at 2 GB and at 3 GB, where one clang held 1.9 GB, and passed with 4 GB on one core. cinch-flatbuffers' `run.py exports`, which builds both packages, was stopped at 3 GB and passed with 6 GB; its peak was not measured | nothing yet. 4 GB is enough, and keeping the output directory avoids the repeat ([callable.md](callable.md), step 8). Splitting your module does not help |
| the crate does not link: "undefined symbol: cinch_compression_leak_check" | the library was cut to what its exports reach, and only Rust calls that function | `publish.py` keeps every function the loaders call |
| a program built against the new crate did not know a name the new crate has (E0599) | `cargo package` gives every file one fixed date, so cargo took the new macro crate for the one it had built. By reasoning, it could also have passed a broken crate | the maintainers' runner dates the unpacked files afresh. Do the same if you build against them twice in one target directory |
| packages would lack the licences of the Cinch libraries compiled in | nothing gathered them | `CINCH_PACKAGE_CREDITS` ([callable.md](callable.md), step 7) |

One more is open: [gaps.md](gaps.md), g11.
