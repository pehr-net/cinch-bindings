//! A library's exports as data: each `foreign export ccall` declaration of the program, read
//! from its source, with the C signature its Cinch type lowers to and the arguments a Rust or
//! Python caller passes. The driver writes them beside the library as `lib<stem>.exports.json`
//! (`manifest`), and each route's fixed loader reads that file: nothing writes a binding per
//! library. project/README.md, "Routes", gives the conventions; this module is where they live.
//!
//! The declaration is read as text, as `foreign export ccall "symbol" name: Type` on one line,
//! and the parameter names from the first equation of `name` (`name p q =`), at the start of a
//! line in the same file. The names decide which buffer the export writes (`out`), so an export
//! with a `RawPtr U8` whose names cannot be read is an error, and the build stops. A type the
//! routes cannot pass yet (an aggregate, an opaque handle) has no C type in the manifest, and a
//! loader refuses that export, naming it.
//!
//! A `Bytes` result has the C type `bytes`: the export returns the value's own handle, which the
//! caller owns. The loader copies its contents out through the library's `bytes_len` and
//! `bytes_data` and then releases it with `drop`. Those and `leak_check`, the runtime's leak
//! check at exit, are the runtime entry points a library keeps, which the manifest names under
//! `runtime` (`runtime_symbols`).
use cinch_bootstrap::json::{self, Json};

/// One C parameter or result: the Cinch type as written and its C type, if the routes pass it.
pub struct Slot {
    pub cinch: String,
    pub c: Option<&'static str>,
}

/// One argument a Rust or Python caller passes: `bytes` is two C parameters, a `RawPtr U8`
/// and the integer after it, its length; every other kind is one parameter of that C type.
/// `out` is the same two C parameters named `out` and `cap`: a buffer the caller lends for the
/// result (cinch-bindings' route/lent), which the loader and the macro supply themselves, so
/// a Rust or Python caller passes nothing for it and gets the bytes back.
pub struct Arg {
    pub name: String,
    pub kind: &'static str,
    pub params: Vec<usize>,
}

pub struct Export {
    pub symbol: String,
    pub cinch: String,
    pub declared: String,
    pub params: Vec<Slot>,
    pub args: Vec<Arg>,
    pub result: Slot,
    /// The result says only accepted (0) or refused (negative, the code negated).
    pub status: bool,
}

impl Export {
    /// The name in Rust and Python: the Cinch name with its hyphens as underscores.
    pub fn name(&self) -> String {
        self.cinch.replace('-', "_")
    }
}

/// The C type of a Cinch type at the boundary, as Stage 3 lowers it (`compiler/cinch/foreign.cinch`,
/// `parameter-for`): fixed-width scalars, pointers, and Unit (`void`).
fn c_type(ty: &str) -> Option<&'static str> {
    let head = ty.split_whitespace().next().unwrap_or("");
    Some(match head {
        "I8" => "i8",
        "I16" => "i16",
        "I32" => "i32",
        "I64" | "Isize" => "i64",
        "U8" => "u8",
        "U16" => "u16",
        "U32" => "u32",
        "U64" | "Usize" => "u64",
        "F32" => "f32",
        "F64" => "f64",
        "Bool" => "bool",
        "RawPtr" | "Ptr" | "MaybeNull" | "Borrowed" => "ptr",
        "()" | "Unit" => "void",
        _ => return None,
    })
}

/// The parts of a type between top-level arrows, each without the effect row that opens it.
fn arrows(ty: &str) -> Vec<String> {
    let (mut parts, mut depth, mut cur) = (vec![], 0i32, String::new());
    let chars: Vec<char> = ty.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            '-' if depth == 0 && chars.get(i + 1) == Some(&'>') => {
                parts.push(std::mem::take(&mut cur));
                i += 2;
                continue;
            }
            _ => {}
        }
        cur.push(c);
        i += 1;
    }
    parts.push(cur);
    parts
        .into_iter()
        .map(|p| {
            let p = p.trim();
            let p = if p.starts_with('[') { p.find(']').map_or(p, |e| p[e + 1..].trim()) } else { p };
            // A refined result, `{ x: T | ... }`, crosses as T.
            let p = match p.strip_prefix('{').and_then(|r| r.split_once(':')) {
                Some((_, rest)) => rest.split('|').next().unwrap_or(rest).trim(),
                None => p,
            };
            p.trim_matches(|c| c == '(' || c == ')').trim().to_owned()
        })
        .map(|p| if p.is_empty() { "()".to_owned() } else { p })
        .collect()
}

/// Whether a declaration's result is a status, written `{ status: I64 | status <= 0 }`: 0 for
/// accepted, a negative number for a refusal. It crosses as its I64, and the name marks it.
fn is_status(ty: &str) -> bool {
    let result = ty.rsplit("->").next().unwrap_or("").trim();
    let result = if result.starts_with('[') { result.find(']').map_or(result, |e| result[e + 1..].trim()) } else { result };
    result
        .strip_prefix('{')
        .and_then(|r| r.split_once(':'))
        .is_some_and(|(name, ty)| name.trim() == "status" && ty.split('|').next().unwrap_or("").trim() == "I64")
}

/// The names the first equation of `name` in `source` gives its parameters, if they are plain names.
fn parameter_names(source: &str, name: &str) -> Vec<String> {
    for line in source.lines().filter(|l| !l.starts_with(char::is_whitespace)) {
        let mut words = line.split_whitespace();
        if words.next() != Some(name) {
            continue;
        }
        let rest: Vec<&str> = words.collect();
        if let Some(eq) = rest.iter().position(|w| *w == "=") {
            let names = &rest[..eq];
            if names.iter().all(|w| w.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_')) {
                return names.iter().map(|w| w.replace('-', "_")).collect();
            }
        }
    }
    vec![]
}

/// Every `foreign export ccall` the sources (one string a file) declare, by symbol, or why one
/// cannot be bound safely.
pub fn exports(sources: &[String]) -> Result<Vec<Export>, String> {
    let mut out: Vec<Export> = vec![];
    for (source, line) in sources.iter().flat_map(|s| s.lines().map(move |l| (s, l))) {
        let Some(rest) = line.trim_start().strip_prefix("foreign export ccall \"") else { continue };
        let Some((symbol, rest)) = rest.split_once('"') else { continue };
        let Some((cinch, ty)) = rest.split_once(':') else { continue };
        let (cinch, ty) = (cinch.trim().to_owned(), ty.trim().to_owned());
        if out.iter().any(|e| e.symbol == symbol) {
            continue;
        }
        let mut parts = arrows(&ty);
        let result = parts.pop().unwrap_or_default();
        // A Unit parameter is no C parameter (`answer: () -> I64` takes none). A `Bytes`
        // parameter is two, C's pointer and length, which the export copies in (Patch Series
        // 0062). `owner[i]` is the Cinch parameter C parameter `i` belongs to.
        let names = parameter_names(source, &cinch);
        let mut params: Vec<Slot> = vec![];
        let mut owner: Vec<usize> = vec![];
        for (k, p) in parts.into_iter().filter(|p| c_type(p) != Some("void")).enumerate() {
            if p == "Bytes" {
                params.push(Slot { c: Some("ptr"), cinch: "RawPtr U8".to_owned() });
                params.push(Slot { c: Some("i64"), cinch: "I64".to_owned() });
                owner.extend([k, k]);
            } else {
                params.push(Slot { c: c_type(&p), cinch: p });
                owner.push(k);
            }
        }
        let name_of = |i: usize| {
            let k = owner.get(i).copied().unwrap_or(i);
            let base = names.get(k).cloned().unwrap_or_else(|| format!("a{k}"));
            // The length half of a `Bytes` parameter: its own name, never `cap`.
            if i > 0 && owner.get(i - 1) == Some(&k) { format!("{base}_len") } else { base }
        };
        let is_byte_ptr = |p: &Slot| p.cinch.split_whitespace().eq(["RawPtr", "U8"]);
        let written = owner.last().map_or(0, |k| k + 1);
        if params.iter().any(is_byte_ptr) && names.len() != written {
            return Err(format!(
                "foreign export {cinch}: its parameters' names could not be read, and they say which buffer it writes; \
                 begin a line of the same file with `{cinch}`, a plain name for each of its {written} parameters, and `=`"
            ));
        }
        let mut args = vec![];
        let mut i = 0;
        while i < params.len() {
            let byte_ptr = is_byte_ptr(&params[i]);
            let int_next = params.get(i + 1).and_then(|p| p.c).is_some_and(|c| c.starts_with('i') || c.starts_with('u'));
            let out_cap = name_of(i) == "out" && name_of(i + 1) == "cap";
            // A length is 64 bits wide, since a caller's buffer may be longer than fewer hold.
            if byte_ptr && int_next && !matches!(params[i + 1].c, Some("i64" | "u64")) {
                return Err(format!(
                    "foreign export {cinch}: the length after `{}` is {}, and must be I64, U64, Isize or Usize",
                    name_of(i),
                    params[i + 1].cinch
                ));
            }
            if byte_ptr && int_next && out_cap {
                if c_type(&result) != Some("i64") {
                    return Err(format!("foreign export {cinch}: it writes `out`, so its result must be I64, not {result}"));
                }
                args.push(Arg { name: name_of(i), kind: "out", params: vec![i, i + 1] });
                i += 2;
            } else if byte_ptr && int_next {
                args.push(Arg { name: name_of(i), kind: "bytes", params: vec![i, i + 1] });
                i += 2;
            } else {
                args.push(Arg { name: name_of(i), kind: params[i].c.unwrap_or("unsupported"), params: vec![i] });
                i += 1;
            }
        }
        out.push(Export {
            symbol: symbol.to_owned(),
            cinch,
            status: is_status(&ty),
            declared: ty,
            params,
            args,
            result: Slot { c: if result == "Bytes" { Some("bytes") } else { c_type(&result) }, cinch: result },
        });
    }
    out.sort_by(|a, b| a.symbol.cmp(&b.symbol));
    Ok(out)
}

/// Whether any export returns `Bytes`, so the library must keep the runtime entry points that
/// read and release one.
pub fn returns_bytes(exports: &[Export]) -> bool {
    exports.iter().any(|e| e.result.c == Some("bytes"))
}

/// The runtime entry points a library keeps, each as its role, as the runtime names it and as
/// the library exports it: the leak check always (`cinch_exit_check`, which under
/// `CINCH_LEAK_CHECK=1` writes the `cinch-leak:` line and returns nonzero on a leak), and the
/// three that read and release a `Bytes` when an export returns one. The library's own prefix
/// keeps two Cinch libraries in one program from defining the same global symbol.
pub fn runtime_symbols(stem: &str, exports: &[Export]) -> Vec<(&'static str, &'static str, String)> {
    let library = stem.replace('-', "_");
    let mut symbols = vec![("leak_check", "cinch_exit_check", format!("{library}_leak_check"))];
    if returns_bytes(exports) {
        symbols.extend([
            ("bytes_len", "cinch_bytes_len", format!("{library}_bytes_len")),
            ("bytes_data", "cinch_bytes_data", format!("{library}_bytes_data")),
            ("drop", "cinch_drop", format!("{library}_drop")),
        ]);
    }
    symbols
}

/// The manifest: what a loader needs to bind every export of `file`, a library of `stem`.
pub fn manifest(stem: &str, files: &[(&str, String)], exports: &[Export]) -> Json {
    let s = |v: &str| Json::Str(v.to_owned());
    let slot = |x: &Slot| json::obj([("cinch", s(&x.cinch)), ("c", x.c.map_or(Json::Null, s))]);
    let list = exports
        .iter()
        .map(|e| {
            json::obj([
                ("name", s(&e.name())),
                ("cinch", s(&e.cinch)),
                ("symbol", s(&e.symbol)),
                ("type", s(&e.declared)),
                ("params", Json::Array(e.params.iter().map(slot).collect())),
                (
                    "args",
                    Json::Array(
                        e.args
                            .iter()
                            .map(|a| {
                                json::obj([
                                    ("name", s(&a.name)),
                                    ("kind", s(a.kind)),
                                    ("params", Json::Array(a.params.iter().map(|&p| Json::Int(p as i128)).collect())),
                                ])
                            })
                            .collect(),
                    ),
                ),
                ("result", slot(&e.result)),
                ("status", Json::Bool(e.status)),
            ])
        })
        .collect();
    let mut doc = json::obj([
        ("_", s("DO NOT CHANGE - Autogenerated by cinch-project. Edit the program's foreign export declarations instead.")),
        ("schema", Json::Int(1)),
        ("library", s(&stem.replace('-', "_"))),
        ("exports", Json::Array(list)),
    ]);
    if let Json::Object(map) = &mut doc {
        for (kind, file) in files {
            map.insert((*kind).to_owned(), s(file));
        }
        let runtime: Vec<(&'static str, Json)> = runtime_symbols(stem, exports).into_iter().map(|(role, _, symbol)| (role, s(&symbol))).collect();
        map.insert("runtime".to_owned(), json::obj(runtime));
    }
    doc
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(files: &[&str]) -> Result<Vec<Export>, String> {
        exports(&files.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    const SIGNATURE: &str = "RawPtr U8 -> I64 -> RawPtr U8 -> I64 -> [IO] I64";

    fn module(equation: &str, signature: &str) -> String {
        format!("f: {signature}\n{equation}\n\nforeign export ccall \"x_f\" f: {signature}\n")
    }

    #[test]
    fn a_buffer_to_write_is_told_from_one_to_read() {
        let e = read(&[&module("f data len out cap = 0", SIGNATURE)]).unwrap();
        assert_eq!(e[0].args.iter().map(|a| (a.name.as_str(), a.kind)).collect::<Vec<_>>(), [("data", "bytes"), ("out", "out")]);
    }

    #[test]
    fn names_come_from_the_exporting_file_alone() {
        let e = read(&["f a b c d = 0\n", &module("f data len out cap = 0", SIGNATURE)]).unwrap();
        assert_eq!(e[0].args[1].kind, "out");
    }

    #[test]
    fn names_that_cannot_be_read_stop_the_build() {
        for equation in ["f (Pair a b) len out cap = 0", "f data len =\n  g", "  f data len out cap = 0", ""] {
            assert!(read(&[&module(equation, SIGNATURE)]).is_err(), "{equation}");
        }
    }

    #[test]
    fn a_narrow_length_or_another_answer_stops_the_build() {
        assert!(read(&[&module("f data len = 0", "RawPtr U8 -> U32 -> I64")]).is_err());
        assert!(read(&[&module("f out cap = 0", "RawPtr U8 -> I64 -> [IO] I32")]).is_err());
        assert!(read(&[&module("f data len = 0", "RawPtr U8 -> U64 -> I64")]).is_ok());
    }

    #[test]
    fn a_status_is_an_i64() {
        let of = |ty: &str| read(&[&module("f data len = 0", &format!("RawPtr U8 -> I64 -> {ty}"))]).unwrap()[0].status;
        assert!(of("{ status: I64 | status <= 0 }"));
        assert!(!of("{ status: I32 | status <= 0 }"));
        assert!(!of("{ n: I64 | n <= 0 }"));
    }
}
