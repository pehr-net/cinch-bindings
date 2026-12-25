//! The standard library's scalar implementations, given to clang at each call site
//! (`--scalar-imports`): a primitive such as `wrapping-add-i64`, which is a call into the
//! library object from any module but the library's own, becomes the instruction it is.
//!
//! This is the import upstream's bootstrap makes for the compiler's own build
//! (`CINCH_SCALAR_IMPORTS=1`, `module_build/scalars.rs`, private to its crate), with the same rule for
//! what is taken: one-block functions from integers to an integer, marked `alwaysinline
//! memory(none) norecurse nounwind`, holding arithmetic alone or one call of another such
//! function. The library object still provides every symbol, and any function the rule does not
//! know stays a call into it.
//!
//! clang takes them by `-mlink-builtin-bitcode`: it makes each one internal to the module that
//! uses it, and gives it that compilation's own target attributes; the attributes it had in
//! the library are not carried over here.

use cinch_bootstrap::{bootstrap_interfaces::content_hash, json::Json, sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::{self, Command},
};

/// The clang flags that import the scalars of the `library.ll` beside `object`; none when it has
/// none. The IR must be the one `manifest`, the base's interfaces, records: another library's could
/// differ from the object in what a function does. The file they name goes under `dir`, called by
/// its own digest, because the object cache keys a flag by its text.
pub fn flags(object: &Path, manifest: &Json, target: &str, dir: &Path, clang: &str) -> Result<Vec<String>, String> {
    let object = object.canonicalize().map_err(|e| format!("{}: {e}", object.display()))?;
    let path = object.with_file_name("library.ll");
    let ir = fs::read(&path).map_err(|e| format!("--scalar-imports: read {}: {e}", path.display()))?;
    if manifest.get_str("ir_content_hash") != Some(content_hash(&ir).as_str()) {
        return Err(format!("--scalar-imports: {} is not the IR of the base's interfaces", path.display()));
    }
    let ir = String::from_utf8(ir).map_err(|e| format!("{}: {e}", path.display()))?;
    let source = selected(&ir);
    if source.is_empty() {
        return Ok(vec![]);
    }
    let bitcode = bitcode(&source, target, dir, clang)?;
    let bitcode = bitcode.to_str().ok_or_else(|| format!("{}: not UTF-8", bitcode.display()))?;
    Ok(["-Xclang", "-mlink-builtin-bitcode", "-Xclang", bitcode].map(str::to_owned).into())
}

/// `source` as bitcode, at `dir/scalars-DIGEST.bc`, put in place whole by a rename. clang writes the
/// name it was given into the bitcode, so it is given the same one each time.
fn bitcode(source: &str, target: &str, dir: &Path, clang: &str) -> Result<PathBuf, String> {
    let io = |what: &Path, e: std::io::Error| format!("{}: {e}", what.display());
    let work = dir.join(format!("work-{}", process::id()));
    fs::create_dir_all(&work).map_err(|e| io(&work, e))?;
    let made = (|| {
        fs::write(work.join("scalars.ll"), source).map_err(|e| io(&work, e))?;
        let run = Command::new(clang)
            .current_dir(&work)
            .args(["-target", target, "-Wno-override-module", "-O1", "-emit-llvm", "-c", "scalars.ll", "-o", "scalars.bc"])
            .output()
            .map_err(|e| format!("{clang}: {e}"))?;
        if !run.status.success() {
            return Err(format!("the library's scalars: {}", String::from_utf8_lossy(&run.stderr)));
        }
        let code = work.join("scalars.bc");
        let digest = sha256::file_hash(&code).map_err(|e| io(&code, e))?;
        let named = dir.join(format!("scalars-{digest}.bc"));
        fs::rename(&code, &named).map_err(|e| io(&named, e))?;
        Ok(named)
    })();
    let _ = fs::remove_dir_all(&work);
    made
}

/// The definitions of `ir` the rule takes, each marked `alwaysinline` and nothing else.
fn selected(ir: &str) -> String {
    let pure: BTreeSet<&str> = ir
        .split("\nattributes ")
        .skip(1)
        .filter_map(|rest| {
            let (id, body) = rest.lines().next()?.split_once(" = { ")?;
            let has = |w: &str| body.split_ascii_whitespace().any(|x| x == w);
            let taken = ["alwaysinline", "memory(none)", "norecurse", "nounwind"].iter().all(|w| has(w));
            (taken && !body.contains("target-")).then_some(id)
        })
        .collect();
    let found: BTreeMap<&str, (Option<&str>, String)> = ir
        .split("\ndefine ")
        .skip(1)
        .filter_map(|def| {
            let (head, rest) = def.split_once('\n')?;
            let (signature, attributes) = head.strip_suffix(" {")?.rsplit_once(' ')?;
            let (result, function) = signature.split_once(" @\"")?;
            let (name, parameters) = function.strip_suffix(')')?.split_once("\"(")?;
            let body = rest.split_once("\n}")?.0;
            let plain = !name.contains(['"', '\\']) && !body.contains(['!', '{', ';', '\\']);
            if !plain || !pure.contains(attributes) || !integer(result) || !parameters.split(", ").all(parameter) {
                return None;
            }
            Some((name, (callee(body)?, format!("define {signature} alwaysinline {{\n{body}\n}}\n"))))
        })
        .collect();
    let taken = |calls: &Option<&str>| match calls {
        None => true,
        Some(name) => matches!(found.get(name), Some((None, _))),
    };
    found.values().filter(|(calls, _)| taken(calls)).map(|(_, text)| text.as_str()).collect()
}

fn integer(ty: &str) -> bool {
    matches!(ty, "i1" | "i8" | "i16" | "i32" | "i64" | "i128")
}

fn parameter(p: &str) -> bool {
    p.is_empty()
        || p.split_once(' ')
            .is_some_and(|(ty, arg)| integer(ty) && arg.strip_prefix("noundef ").unwrap_or(arg).starts_with('%'))
}

/// The one function a body calls, `Some(None)` for a body of arithmetic alone, and `None` for one
/// that does anything else.
fn callee(body: &str) -> Option<Option<&str>> {
    let mut found = None;
    for line in body.lines().map(str::trim) {
        if line.is_empty() || line == "entry:" || line.starts_with("ret i") && !line.contains('@') {
            continue;
        }
        let (_, value) = line.strip_prefix('%')?.split_once(" = ")?;
        match value.split_once(' ')?.0 {
            "add" | "sub" | "mul" | "and" | "or" | "xor" | "shl" | "ashr" | "lshr" | "icmp" | "select" | "trunc"
            | "zext" | "sext" | "bitcast"
                if !value.contains('@') => {}
            "call" if found.is_none() && value.matches('@').count() == 1 => {
                found = Some(value.split_once("@\"")?.1.split_once("\"(")?.0)
            }
            _ => return None,
        }
    }
    Some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ATTRIBUTES: &str = "\nattributes #3 = { alwaysinline memory(none) norecurse nounwind }\n\
        attributes #4 = { alwaysinline memory(none) norecurse nounwind \"target-features\"=\"+avx\" }\n\
        attributes #5 = { nounwind }\n";

    fn names(body: &str) -> Vec<String> {
        selected(&format!("{body}{ATTRIBUTES}"))
            .lines()
            .filter_map(|l| Some(l.strip_prefix("define ")?.split('"').nth(1)?.to_owned()))
            .collect()
    }

    fn function(name: &str, attributes: &str, line: &str) -> String {
        format!("\ndefine i64 @\"{name}\"(i64 noundef %x) {attributes} {{\nentry:\n  {line}\n  ret i64 %r\n}}\n")
    }

    #[test]
    fn arithmetic_and_a_wrapper_of_it_are_taken() {
        let ir = function("step", "#3", "%r = add i64 %x, 1") + &function("wrap", "#3", "%r = call i64 @\"step\"(i64 %x)");
        assert_eq!(names(&ir), ["step", "wrap"]);
        assert!(!selected(&format!("{ir}{ATTRIBUTES}")).contains('#'), "the library's attributes stay behind");
    }

    #[test]
    fn anything_else_stays_a_call() {
        for (attributes, line) in [
            ("#3", "%r = load i64, ptr @data"),
            ("#3", "%r = load i64, ptr %p"),
            ("#3", "%r = call i64 @\"elsewhere\"(i64 %x)"),
            ("#3", "%r = udiv i64 1, %x"),
            ("#3", "br label %next"),
            ("#3", "%r = add i64 %x, 1, !dbg !7"),
            ("#4", "%r = add i64 %x, 1"),
            ("#5", "%r = add i64 %x, 1"),
        ] {
            assert!(names(&function("f", attributes, line)).is_empty(), "{attributes} {line}");
        }
        let chain = function("a", "#3", "%r = add i64 %x, 1")
            + &function("b", "#3", "%r = call i64 @\"a\"(i64 %x)")
            + &function("c", "#3", "%r = call i64 @\"b\"(i64 %x)");
        assert_eq!(names(&chain), ["a", "b"], "one call deep");
        assert!(names("\ndefine double @\"d\"(double %x) #3 {\n  ret double %x\n}\n").is_empty());
    }

    #[test]
    fn the_ir_must_be_the_one_the_interfaces_record() {
        let dir = std::env::temp_dir().join(format!("cinch-scalars-{}", process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("library.o"), "").unwrap();
        fs::write(dir.join("library.ll"), "\ndefine i64 @\"open\"(i64 %x) {\n  ret i64 %x\n}\n").unwrap();
        let ir = fs::read(dir.join("library.ll")).unwrap();
        let ask = |recorded: &[u8]| {
            let manifest = cinch_bootstrap::json::obj([("ir_content_hash", Json::Str(content_hash(recorded)))]);
            flags(&dir.join("library.o"), &manifest, "x86_64-unknown-linux-gnu", &dir, "/nonexistent/clang")
        };
        let (stale, own) = (ask(b"another library"), ask(&ir));
        let _ = fs::remove_dir_all(&dir);
        assert!(stale.unwrap_err().contains("is not the IR of the base's interfaces"));
        assert!(own.unwrap().is_empty(), "nothing to take, so clang is not run");
    }
}
