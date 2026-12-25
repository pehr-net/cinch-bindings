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

use cinch_bootstrap::{
    bootstrap_interfaces::content_hash,
    json::Json,
    sha256,
    sys::{flock_file, LOCK_EX},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
};

/// Refuse a library object other than the one `manifest`, the base's interfaces, records: a program
/// would be checked against one library and linked with another.
pub fn check_object(object: &Path, manifest: &Json) -> Result<(), String> {
    recorded(object, manifest, "object_content_hash", "object").map(drop)
}

fn recorded(path: &Path, manifest: &Json, field: &str, what: &str) -> Result<Vec<u8>, String> {
    let bytes = fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    if manifest.get_str(field) != Some(content_hash(&bytes).as_str()) {
        return Err(format!("{} is not the {what} of the base's interfaces", path.display()));
    }
    Ok(bytes)
}

/// The clang flags that import the scalars of the `library.ll` beside `object`; none when it has
/// none. It must be the IR `manifest`, the base's interfaces, records, as `check_object` asks of the
/// object: one build wrote both, so what is inlined here is what the object holds.
/// It is compiled in `own`, a place no other build works in. The file the flags name goes under `dir`, which
/// builds may share, called by its own digest, because the object cache keys a flag by its text.
pub fn flags(object: &Path, manifest: &Json, target: &str, own: &Path, dir: &Path, clang: &str) -> Result<Vec<String>, String> {
    let object = object.canonicalize().map_err(|e| format!("{}: {e}", object.display()))?;
    let path = object.with_file_name("library.ll");
    let ir = recorded(&path, manifest, "ir_content_hash", "IR")?;
    let ir = String::from_utf8(ir).map_err(|e| format!("{}: {e}", path.display()))?;
    let source = selected(&ir);
    if source.is_empty() {
        return Ok(vec![]);
    }
    let bitcode = bitcode(&source, own, dir, |work| compile(work, target, clang))?;
    let bitcode = bitcode.to_str().ok_or_else(|| format!("{}: not UTF-8", bitcode.display()))?;
    Ok(["-Xclang", "-mlink-builtin-bitcode", "-Xclang", bitcode].map(str::to_owned).into())
}

/// `source` as bitcode, at `dir/scalars-DIGEST.bc`. clang writes the name it was given into the bitcode, so it
/// is given the same one each time, in `own`: under `dir` two builds could take one name for their
/// source, since process numbers repeat between sandboxes, and one would compile the other's.
/// The finished file is put in place whole, under a lock, and one that is there already is left.
fn bitcode(source: &str, own: &Path, dir: &Path, compile: impl Fn(&Path) -> Result<(), String>) -> Result<PathBuf, String> {
    let io = |what: &Path, e: std::io::Error| format!("{}: {e}", what.display());
    let work = own.join("scalars-made");
    for d in [work.as_path(), dir] {
        fs::create_dir_all(d).map_err(|e| io(d, e))?;
    }
    fs::write(work.join("scalars.ll"), source).map_err(|e| io(&work, e))?;
    compile(&work)?;
    let code = work.join("scalars.bc");
    let digest = sha256::file_hash(&code).map_err(|e| io(&code, e))?;
    let named = dir.join(format!("scalars-{digest}.bc"));
    let lock = dir.join("scalars.lock");
    let held = fs::File::create(&lock).map_err(|e| io(&lock, e))?;
    flock_file(&held, LOCK_EX).map_err(|e| io(&lock, e))?;
    if sha256::file_hash(&named).ok().as_ref() != Some(&digest) {
        let partial = named.with_extension("partial");
        fs::copy(&code, &partial).map_err(|e| io(&partial, e))?;
        fs::rename(&partial, &named).map_err(|e| io(&named, e))?;
    }
    Ok(named)
}

/// Compiles `work/scalars.ll` to `work/scalars.bc`.
fn compile(work: &Path, target: &str, clang: &str) -> Result<(), String> {
    let run = Command::new(clang)
        .current_dir(work)
        .args(["-target", target, "-Wno-override-module", "-O1", "-emit-llvm", "-c", "scalars.ll", "-o", "scalars.bc"])
        .output()
        .map_err(|e| format!("{clang}: {e}"))?;
    if !run.status.success() {
        return Err(format!("the library's scalars: {}", String::from_utf8_lossy(&run.stderr)));
    }
    Ok(())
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

const UNDEFINED: [&str; 6] = ["nsw", "nuw", "exact", "disjoint", "nneg", "samesign"];

/// The one function a body calls, `Some(None)` for a body of arithmetic alone, and `None` for one
/// that does anything else.
///
/// A word that makes a result undefined for some operands (`nsw`, a return `range(..)`) is refused
/// too: inlined, such a result can change the code around it, which a call hides.
fn callee(body: &str) -> Option<Option<&str>> {
    let mut found = None;
    for line in body.lines().map(str::trim) {
        if line.is_empty() || line == "entry:" || line.starts_with("ret i") && !line.contains('@') {
            continue;
        }
        let (_, value) = line.strip_prefix('%')?.split_once(" = ")?;
        if value.contains("range(") || value.split(' ').any(|w| UNDEFINED.contains(&w)) {
            return None;
        }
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
            ("#3", "%r = add nsw i64 %x, 1"),
            ("#3", "%r = shl nuw i64 %x, 1"),
            ("#3", "%r = lshr exact i64 %x, 1"),
            ("#3", "%r = or disjoint i64 %x, 1"),
            ("#3", "%r = zext nneg i32 %y to i64"),
            ("#3", "%r = icmp samesign ult i64 %x, 1"),
            ("#4", "%r = add i64 %x, 1"),
            ("#5", "%r = add i64 %x, 1"),
        ] {
            assert!(names(&function("f", attributes, line)).is_empty(), "{attributes} {line}");
        }
        let chain = function("a", "#3", "%r = add i64 %x, 1")
            + &function("b", "#3", "%r = call i64 @\"a\"(i64 %x)")
            + &function("c", "#3", "%r = call i64 @\"b\"(i64 %x)");
        assert_eq!(names(&chain), ["a", "b"], "one call deep");
        let ranged = function("a", "#3", "%r = add i64 %x, 1")
            + &function("b", "#3", "%r = call range(i64 0, 9) i64 @\"a\"(i64 %x)");
        assert_eq!(names(&ranged), ["a"], "a result outside its range is undefined");
        assert!(names("\ndefine double @\"d\"(double %x) #3 {\n  ret double %x\n}\n").is_empty());
    }

    #[test]
    fn the_object_and_the_ir_must_be_the_ones_the_interfaces_record() {
        let dir = std::env::temp_dir().join(format!("cinch-scalars-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (object, ir): (&[u8], &[u8]) = (b"object", b"\ndefine i64 @\"open\"(i64 %x) {\n  ret i64 %x\n}\n");
        fs::write(dir.join("library.o"), object).unwrap();
        fs::write(dir.join("library.ll"), ir).unwrap();
        let ask = |field: &'static str, bytes: &[u8]| {
            let manifest = cinch_bootstrap::json::obj([(field, Json::Str(content_hash(bytes)))]);
            let object = dir.join("library.o");
            (check_object(&object, &manifest), flags(&object, &manifest, "x86_64-unknown-linux-gnu", &dir, &dir, "/nonexistent/clang"))
        };
        let (own_object, no_ir) = ask("object_content_hash", object);
        let (no_object, own_ir) = ask("ir_content_hash", ir);
        let (other_object, _) = ask("object_content_hash", b"another");
        let (_, other_ir) = ask("ir_content_hash", b"another");
        let _ = fs::remove_dir_all(&dir);
        for refused in [no_object, other_object] {
            assert!(refused.unwrap_err().contains("library.o is not the object of the base's interfaces"));
        }
        for refused in [no_ir, other_ir] {
            assert!(refused.unwrap_err().contains("library.ll is not the IR of the base's interfaces"));
        }
        own_object.unwrap();
        assert!(own_ir.unwrap().is_empty(), "nothing to take, so clang is not run");
    }

    /// Two builds that share a cache and have one process number, as in two sandboxes: here two threads. The
    /// compiler is one that takes a while and then copies what its source has become. It starts no
    /// process: one started here would hold, until it runs its program, the locks work.rs's tests take.
    #[test]
    fn two_builds_with_one_process_number_get_their_own_scalars() {
        let dir = std::env::temp_dir().join(format!("cinch-scalars-two-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let slow = |work: &Path| {
            std::thread::sleep(std::time::Duration::from_millis(200));
            fs::copy(work.join("scalars.ll"), work.join("scalars.bc")).map(drop).map_err(|e| e.to_string())
        };
        let build = |own: &str, source: &str| {
            let named = bitcode(source, &dir.join(own), &dir.join("shared"), slow).unwrap();
            (fs::read_to_string(&named).unwrap(), named)
        };
        let ((first, at), (second, other)) = std::thread::scope(|s| {
            let one = s.spawn(|| build("one", "one library"));
            let two = s.spawn(|| build("two", "another"));
            (one.join().unwrap(), two.join().unwrap())
        });
        assert_eq!((first.as_str(), second.as_str()), ("one library", "another"));
        assert_ne!(at, other);
        // A file that is not what its name says is replaced; a good one is left as it is.
        let made = |p: &Path| fs::metadata(p).unwrap().modified().unwrap();
        let before = made(&at);
        assert_eq!(build("three", "one library").1, at);
        assert_eq!(made(&at), before);
        fs::write(&at, "cut sh").unwrap();
        assert_eq!(build("three", "one library").0, "one library");
        fs::remove_dir_all(&dir).unwrap();
    }
}
