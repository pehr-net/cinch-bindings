//! cinch-arrow timed from Rust, against arrow-rs, in one process on one clock.
//!
//!     embed PATH
//!
//! Calls cinch-arrow through its crate (`cinch_arrow::sum`, the `rust` route: the crate's
//! build script builds cinch-arrow.cinch with cinch-project and links it, static) and arrow-rs
//! through the competitors' `cmp_arrow_rs_sum`, each around one call that maps the Arrow IPC
//! file at PATH, reads its table in place and sums every integer column, nulls as zero. Eight
//! rounds, the two libraries interleaved in each; prints one line per library per round:
//! name, nanoseconds, sum. bench/embed.py drops the first round and takes medians.
//!
//! Exit status: 0 done, 1 the two sums differ, 64 a bad command line.

use cinch_arrow_competitors::{cmp_arrow_rs_sum, cmp_now_ns};

const ROUNDS: usize = 8;

fn timed(name: &str, sum: impl Fn() -> i64) -> i64 {
    let t0 = cmp_now_ns();
    let s = sum();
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
    for _ in 0..ROUNDS {
        let cinch = timed("cinch-arrow", || cinch_arrow::sum(path));
        let rs = timed("arrow-rs", || cmp_arrow_rs_sum(path.as_ptr(), path.len() as i64));
        if cinch != rs {
            eprintln!("embed: cinch-arrow {cinch} and arrow-rs {rs} differ");
            std::process::exit(1)
        }
    }
}
