//! The Rust half of the export routes' type test: calls each export of route-exports.cinch
//! through its crate and prints one line per answer, `name value`. check.py prints the same
//! lines from Python; `infra/stage3.py routes` compares the two and the expected answers.
//!
//! Exit status: 0 done; 1 an answer is not the one expected.

fn main() {
    let mut lines: Vec<(String, String, String)> = vec![];
    let mut put = |name: &str, got: String, want: &str| lines.push((name.to_owned(), got, want.to_owned()));
    put("next_i8(127)", route_exports::next_i8(127).to_string(), "-128");
    put("next_i8(-1)", route_exports::next_i8(-1).to_string(), "0");
    put("next_i16(32767)", route_exports::next_i16(32767).to_string(), "-32768");
    put("next_i32(2147483647)", route_exports::next_i32(i32::MAX).to_string(), "-2147483648");
    put("next_i64(9223372036854775807)", route_exports::next_i64(i64::MAX).to_string(), "-9223372036854775808");
    put("next_u8(255)", route_exports::next_u8(255).to_string(), "0");
    put("next_u16(65535)", route_exports::next_u16(u16::MAX).to_string(), "0");
    put("next_u32(4294967295)", route_exports::next_u32(u32::MAX).to_string(), "0");
    put("next_u64(18446744073709551615)", route_exports::next_u64(u64::MAX).to_string(), "0");
    put("next_isize(-2)", route_exports::next_isize(-2).to_string(), "-1");
    put("next_usize(41)", route_exports::next_usize(41).to_string(), "42");
    put("half_f64(3.0)", route_exports::half_f64(3.0).to_string(), "1.5");
    put("half_f32(0.5)", route_exports::half_f32(0.5).to_string(), "0.25");
    put("half_f64(inf)", route_exports::half_f64(f64::INFINITY).to_string(), "inf");
    put("mix(1, 2.5, 4)", route_exports::mix(1, 2.5, 4).to_string(), "11");
    put("answer()", route_exports::answer().to_string(), "42");
    route_exports::nothing(7);
    put("nothing(7)", "()".into(), "()");
    put("byte_sum(\"abc\")", route_exports::byte_sum("abc").to_string(), "294");
    put("byte_sum(b\"\\xff\\x00\")", route_exports::byte_sum([0xffu8, 0]).to_string(), "255");
    put("byte_sum(\"\")", route_exports::byte_sum("").to_string(), "0");
    put("chars(\"h\u{e9}llo\")", route_exports::chars("h\u{e9}llo").to_string(), "5");
    put("chars(b\"\\xff\")", route_exports::chars([0xffu8]).to_string(), "-1");
    put("reversed(\"abc\")", format!("{:?}", route_exports::reversed("abc")), "[99, 98, 97]");
    put("reversed(\"\")", format!("{:?}", route_exports::reversed("")), "[]");
    let big: Vec<u8> = (0..400).flat_map(|_| 0..=255u8).collect();
    put("reversed(100000 bytes)", (0..50).map(|_| route_exports::reversed(&big).len()).sum::<usize>().to_string(), "5120000");
    put("echo(\"abc\")", format!("{:?}", route_exports::echo("abc")), "[97, 98, 99]");
    put("echo(\"\")", format!("{:?}", route_exports::echo("")), "[]");
    let mib = vec![0u8; 1 << 20];
    put("echo(1 MiB) x20", (0..20).map(|_| route_exports::echo(&mib).len()).sum::<usize>().to_string(), "20971520");
    put("pick(true, \"ab\", \"cde\")", format!("{:?}", route_exports::pick(true, "ab", "cde")), "[97, 98]");
    put("pick(false, \"ab\", \"cde\")", format!("{:?}", route_exports::pick(false, "ab", "cde")), "[99, 100, 101]");
    put("both(true, true)", route_exports::both(true, true).to_string(), "true");
    put("both(true, false)", route_exports::both(true, false).to_string(), "false");
    put("flip(false)", route_exports::flip(false).to_string(), "true");
    let mut wrong = false;
    for (name, got, want) in &lines {
        println!("{name} {got}");
        if got != want {
            eprintln!("check: {name} gave {got}, not {want}");
            wrong = true;
        }
    }
    // Under CINCH_LEAK_CHECK=1 this writes the runtime's `cinch-leak:` line.
    wrong |= !route_exports::leak_check();
    std::process::exit(i32::from(wrong));
}
