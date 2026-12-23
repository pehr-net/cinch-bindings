; Linked into every library cinch-project builds (`--lib`): what a Cinch program's generated
; `main` sets up before its code runs, done when the library is loaded, since the caller
; supplies `main`. LLVM IR, made an object by llc for the library's target.
;
; Stage 3 compiles every program to count references, and its `main` tells the runtime so
; (`cinch_reclaim_enable`) before anything else; the runtime then reclaims task bodies and
; results. A program's other start-up steps stay with `main`: argv (a library's
; `process-args` is empty), the guarded program thread and the startup pool (an export runs
; on its caller's thread and stack). project/README.md, "Library mode", states the rule a
; caller keeps.

declare void @cinch_reclaim_enable()

@llvm.global_ctors = appending global [1 x { i32, ptr, ptr }] [{ i32, ptr, ptr } { i32 65535, ptr @cinch_reclaim_enable, ptr null }]
