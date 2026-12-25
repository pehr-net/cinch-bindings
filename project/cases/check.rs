//! A library's route cases from Rust (cinch-ports docs/callable.md, b3): the same file for every
//! library, the binary of the consumer crate the porting kit's `exports` step writes, run as
//! `route-cases CASES`. CASES is the port's case directory; its cases.json lists each case as
//! project/cases/check.py says. Each export is called by name through the crate's `cases::call`.
//!
//! Prints the line per case that check.py prints from Python; under CINCH_LEAK_CHECK=1 it ends
//! with the library's leak check.
//!
//! Exit status: 0 every case gave its answer; 1 one did not; 2 the cases could not be read.

use std::{fs, path::Path, process};

use serde_json::Value;
use sha2::{Digest, Sha256};

/// The library's crate, under the name `library` the consumer's Cargo.toml gives it.
use library::cases::{Answer, Arg, call};

fn fail(message: String) -> ! {
    eprintln!("route-cases: {message}");
    process::exit(2)
}

/// One of a case's arguments, holding its own bytes.
enum Given {
    Bytes(Vec<u8>),
    Int(i128),
}

fn given(dir: &Path, arg: &Value) -> Result<Given, String> {
    if let Some(n) = arg.as_i64().map(i128::from).or(arg.as_u64().map(i128::from)) {
        return Ok(Given::Int(n));
    }
    if let Some(b) = arg.as_bool() {
        return Ok(Given::Int(i128::from(b)));
    }
    if let Some(file) = arg["file"].as_str() {
        return fs::read(dir.join(file)).map(Given::Bytes).map_err(|e| format!("{file}: {e}"));
    }
    let hex = arg["hex"].as_str().ok_or(format!("{arg} is no argument a case gives"))?;
    if !hex.is_ascii() || hex.len() % 2 != 0 {
        return Err(format!("{hex:?} is not hex"));
    }
    let byte = |i| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|e| format!("{hex:?}: {e}"));
    (0..hex.len()).step_by(2).map(byte).collect::<Result<_, _>>().map(Given::Bytes)
}

fn main() {
    let dir = std::env::args().nth(1).unwrap_or_else(|| fail("give the case directory".into()));
    let dir = Path::new(&dir);
    let text = fs::read_to_string(dir.join("cases.json")).unwrap_or_else(|e| fail(format!("cases.json: {e}")));
    let doc: Value = serde_json::from_str(&text).unwrap_or_else(|e| fail(format!("cases.json: {e}")));
    let mut wrong = false;
    for case in doc["cases"].as_array().into_iter().flatten() {
        let name = case["name"].as_str().unwrap_or("?");
        let held: Vec<Given> = case["args"].as_array().into_iter().flatten()
            .map(|a| given(dir, a).unwrap_or_else(|e| fail(format!("{name}: {e}"))))
            .collect();
        let args: Vec<Arg> = held.iter().map(|g| match g {
            Given::Bytes(b) => Arg::Bytes(b),
            Given::Int(n) => Arg::Int(*n),
        }).collect();
        let got = match call(case["export"].as_str().unwrap_or(""), &args) {
            Ok(Answer::Bytes(out)) => {
                let sum: String = Sha256::digest(&out).iter().map(|b| format!("{b:02x}")).collect();
                format!("bytes {} {sum}", out.len())
            }
            Ok(Answer::Int(n)) => format!("returns {n}"),
            Ok(Answer::Accepted) => "accepted".to_owned(),
            Ok(Answer::Refused(code)) => format!("refused {code}"),
            Err(e) => fail(format!("{name}: {e}")),
        };
        let want = if let Some(code) = case.get("error") {
            format!("refused {code}")
        } else if case.get("accepted").is_some() {
            "accepted".to_owned()
        } else if let Some(n) = case.get("returns") {
            format!("returns {n}")
        } else {
            format!("bytes {} {}", case["output_len"], case["output_sha256"].as_str().unwrap_or(""))
        };
        println!("{name} {got}");
        if got != want {
            eprintln!("route-cases: {name} gave {got}, not {want}");
            wrong = true;
        }
    }
    wrong |= !library::leak_check();
    process::exit(i32::from(wrong));
}
