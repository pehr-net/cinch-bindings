//! `consumer PATH EXPECTED`: calls `cinch_arrow::sum(PATH)` through the crate as crates.io
//! would serve it and exits 0 when the sum is EXPECTED, 1 when it is not, 64 on a bad command
//! line.
use std::{env, process};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let [path, expected] = args.as_slice() else {
        eprintln!("usage: consumer PATH EXPECTED");
        process::exit(64)
    };
    let Ok(expected) = expected.parse::<i64>() else {
        eprintln!("consumer: EXPECTED is not an integer: {expected}");
        process::exit(64)
    };
    let total = cinch_arrow::sum(path);
    println!("cinch_arrow::sum({path}) = {total}");
    process::exit(if total == expected { 0 } else { 1 })
}
