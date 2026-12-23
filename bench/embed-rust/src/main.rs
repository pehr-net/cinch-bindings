//! cinch-arrow timed from Rust, against arrow-rs, in one process on one clock.
//!
//!     embed PATH
//!
//! Calls `cmp_cinch_arrow_sum`, from the Cinch library `cinch-project --lib` builds
//! (cinch-arrow.cinch), and arrow-rs through this crate's `cmp_arrow_rs_sum`, each
//! around one call that maps the Arrow IPC file at PATH, reads its table in place and
//! sums every integer column, nulls as zero. The Cinch library is linked at build time
//! (`CINCH_ARROW_LIB`, build.rs), shared or static. Eight rounds, the two libraries
//! interleaved in each; prints one line per library per round: name, nanoseconds, sum.
//! bench/embed.py drops the first round and takes medians.
//!
//! Exit status: 0 done, 1 the two sums differ, 64 a bad command line.

use cinch_arrow_competitors::{cmp_arrow_rs_sum, cmp_now_ns};

unsafe extern "C" {
    fn cmp_cinch_arrow_sum(path: *const u8, path_len: i64) -> i64;
}

const ROUNDS: usize = 8;

fn timed(name: &str, path: &[u8], sum: impl Fn(*const u8, i64) -> i64) -> i64 {
    let t0 = cmp_now_ns();
    let s = sum(path.as_ptr(), path.len() as i64);
    let t1 = cmp_now_ns();
    println!("{name} {} {s}", t1 - t0);
    s
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, path] = args.as_slice() else {
        eprintln!("usage: embed PATH");
        std::process::exit(64)
    };
    let path = path.as_bytes();
    for _ in 0..ROUNDS {
        // SAFETY: the library reads `len` bytes at `path`, held for the call.
        let cinch = timed("cinch-arrow", path, |p, n| unsafe { cmp_cinch_arrow_sum(p, n) });
        let rs = timed("arrow-rs", path, |p, n| cmp_arrow_rs_sum(p, n));
        if cinch != rs {
            eprintln!("embed: cinch-arrow {cinch} and arrow-rs {rs} differ");
            std::process::exit(1)
        }
    }
}
