//! A library's route cases from Rust (cinch-ports docs/callable.md, b3): the same file for every
//! library, the `route-cases` binary of the crate the porting kit's exports step writes for the
//! library, run as `route-cases CASES`. CASES is the port's case directory, whose cases.json
//! lists each case: `export` called with the bytes of the file `input` and then the integers
//! `args`, giving output of `output_len` bytes with SHA-256 `output_sha256`, or refused with code
//! `error`. Each export is found by name through the crate's `bytes_export`.
//!
//! Prints one line per case, `name ok LENGTH SHA256` or `name refused CODE`, the lines
//! project/cases/check.py prints from Python; under CINCH_LEAK_CHECK=1 it ends with the
//! library's leak check.
//!
//! Exit status: 0 every case gave its answer; 1 one did not; 2 the cases could not be read.

use std::{fs, path::PathBuf, process};

use serde_json::Value;
use sha2::{Digest, Sha256};

/// The library's crate, under the name `library` the kit's Cargo.toml gives it.
use library as lib;

fn fail(message: String) -> ! {
    eprintln!("route-cases: {message}");
    process::exit(2)
}

fn main() {
    let dir = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| fail("give the case directory".into())));
    let text = fs::read_to_string(dir.join("cases.json")).unwrap_or_else(|e| fail(format!("cases.json: {e}")));
    let doc: Value = serde_json::from_str(&text).unwrap_or_else(|e| fail(format!("cases.json: {e}")));
    let mut wrong = false;
    for case in doc["cases"].as_array().into_iter().flatten() {
        let name = case["name"].as_str().unwrap_or("?");
        let export = case["export"].as_str().unwrap_or("");
        let Some((count, call)) = lib::bytes_export(export) else {
            fail(format!("{name}: the library has no export {export:?} taking bytes and integers"))
        };
        let input = fs::read(dir.join(case["input"].as_str().unwrap_or(""))).unwrap_or_else(|e| fail(format!("{name}: {e}")));
        let args: Vec<i64> = case["args"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect();
        if args.len() != count {
            fail(format!("{name}: {export} takes {count} integers after the bytes, the case gives {}", args.len()));
        }
        let got = match call(&input, &args) {
            Ok(out) => format!("ok {} {}", out.len(), Sha256::digest(&out).iter().map(|b| format!("{b:02x}")).collect::<String>()),
            Err(e) => format!("refused {}", e.code),
        };
        let want = match case.get("error") {
            Some(code) => format!("refused {code}"),
            None => format!("ok {} {}", case["output_len"], case["output_sha256"].as_str().unwrap_or("")),
        };
        println!("{name} {got}");
        if got != want {
            eprintln!("route-cases: {name} gave {got}, not {want}");
            wrong = true;
        }
    }
    wrong |= !lib::leak_check();
    process::exit(i32::from(wrong));
}
