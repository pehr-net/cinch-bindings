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
    let mut wrong = false;
    for (name, got, want) in &lines {
        println!("{name} {got}");
        if got != want {
            eprintln!("check: {name} gave {got}, not {want}");
            wrong = true;
        }
    }
    std::process::exit(i32::from(wrong));
}
