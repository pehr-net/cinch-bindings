/* Linked into every library cinch-project builds (`--lib`): what a Cinch program's
 * generated `main` sets up before its code runs, done when the library is loaded,
 * since the caller supplies `main`.
 *
 * Stage 3 compiles every program to count references, and its `main` tells the
 * runtime so (`cinch_reclaim_enable`) before anything else; the runtime then
 * reclaims task bodies and results. A program's other start-up steps stay with
 * `main`: argv (a library's `process-args` is empty), the guarded program thread
 * and the startup pool (an export runs on its caller's thread and stack).
 * project/README.md, "Library mode", states the rule a caller keeps. */
extern void cinch_reclaim_enable(void);

__attribute__((constructor)) static void cinch_library_init(void) {
    cinch_reclaim_enable();
}
