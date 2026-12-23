# cinch-project

Builds a Cinch program of several modules with the self-hosted Stage 3 compiler, on the VM
only (`python3 infra/stage3.py program ENTRY`). Stage 3 compiles one module at a time; this
driver hands the program's modules to upstream's `cinch-bootstrap` crate, which joins them,
and links the result. `src/main.rs` opens with the full command line; this file says what a
build gives and what a caller keeps.

## Library mode

```bash
cinch-project ... --lib shared ENTRY   # OUT/lib<stem>.so
cinch-project ... --lib static ENTRY   # OUT/lib<stem>.a
```

The entry declares `foreign export ccall "symbol" name: Type` for each function a caller
gets, and has no `main`: the caller supplies it (Cinch's CONFORMANCE.md, D65). The stem's
hyphens become underscores, so `cinch-arrow.cinch` gives `libcinch_arrow.so`.
`cinch-arrow.cinch` is the example, called from Rust (`competitors/src/bin/embed.rs`) and
from Python (`bench/embed-python.py`, ctypes).

What the build does:

- **Every module is compiled position-independent** (`-fPIC`, and ThinLTO told
  `-relocation-model=pic`, since bitcode compiled from IR carries no PIC level).
- **The library's only global symbols are its exports.** The objects, the standard library
  object and the runtime archive are merged into one relocatable object (`ld.lld -r`, which
  also runs ThinLTO at `--opt 2`), and every symbol but the exports is made local
  (`llvm-objcopy --keep-global-symbols`). The runtime is a Rust static library, so this is
  what lets a Rust program link the library, static or shared, beside its own std and
  allocator. It is also what lets a shared library link at all: Stage 3's symbol names
  carry `@` (`data/list.map@RO`), which an ELF linker reads as a symbol version.
- **A shared library has text relocations** (`-z notext`, `DT_TEXTREL`). Stage 3 puts an
  absolute pointer in the prefix data of each closure entry, inside `.text`, which no PIC
  flag makes relative. The loader patches those pages at load time, so they are not shared
  between processes, and a system that forbids text relocations (SELinux `execmod`) refuses
  the library. A static library's caller links with `-Wl,-z,notext` when it builds a
  position-independent executable, as Rust does by default (`competitors/build.rs`).
- **A constructor tells the runtime the program counts references**
  (`src/library-init.c`, calling `cinch_reclaim_enable`), the first thing a generated
  `main` does.

**The rule a caller keeps.** An export runs on the caller's thread and stack. Of what a
Cinch `main` sets up, a library gets the reference-counting switch, at load; the rest stays
with `main`:

- `process-args` is empty: there is no argv.
- There is no guarded program thread. A Cinch `main` runs on a thread with a large reserved
  stack, where overflowing it is exit 73; an export runs on the caller's stack, where deep
  recursion overflows it as a C function's would. cinch-arrow's reader recurses only as
  deep as a type's nesting (64 at most).
- Each calling thread gets its own heap on its first allocation, so exports may be called
  from several threads at once; what a call allocates is freed as in a program (200 calls
  of `cmp_cinch_arrow_sum` from Python: resident memory unchanged; four threads at once:
  the same sum).
- An export's effect row must be `Direct` (the compiler enforces it): nothing unwinds
  across the C boundary. A fault exits the process, as it would a Cinch program. Tasks
  spawned inside an export are untested.
- Memory a caller lends (a path's bytes) is read during the call only; an export that keeps
  it copies it, as `cinch-arrow.cinch` does.
- `--link` arguments go to a shared library's link; a static library's caller links what
  the library needs (`-ldl -lpthread -lm`, which a Rust or C program has anyway).

A static library holds the whole standard library object and runtime, unstripped (81 MB
for cinch-arrow); the caller's link keeps what is used. The shared one is 5 MB.

What the compiler could do instead is in docs/cross-language.md, "Library mode on Stage 3".
