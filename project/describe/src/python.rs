//! A Python package's API from what `python/describe.py` reads when it imports the package:
//! each public function, class, method and property, its annotations as text, and the
//! declaration the `pypi` route calls it with.
use crate::model::{cinch_name, Decl, Description, Item, Section, Slot};
use serde::Deserialize;

#[derive(Deserialize)]
pub struct Package {
    pub name: String,
    pub version: String,
    pub source: String,
    pub python: String,
    pub doc: Option<String>,
    pub items: Vec<Entry>,
}

#[derive(Deserialize)]
pub struct Entry {
    pub kind: String,
    pub name: String,
    pub symbol: String,
    #[serde(default)]
    pub params: Option<Vec<Param>>,
    #[serde(default)]
    pub returns: Option<String>,
    #[serde(default)]
    pub signature: Option<String>,
    pub doc: Option<String>,
    #[serde(default)]
    pub value: Option<String>,
    #[serde(default)]
    pub bases: Vec<Option<String>>,
}

#[derive(Deserialize)]
pub struct Param {
    pub name: String,
    pub kind: String,
    pub annotation: Option<String>,
    pub default: Option<String>,
}

pub fn describe(p: Package) -> Description {
    let mut functions = Section { title: "Functions".into(), doc: None, items: vec![], notes: vec![] };
    let mut classes: Vec<Section> = vec![];
    let mut constants = Section { title: "Constants".into(), doc: None, items: vec![], notes: vec![] };
    let mut modules = Section { title: "Submodules and aliases".into(), doc: None, items: vec![], notes: vec![] };
    let module = p.name.clone();
    for e in p.items {
        match e.kind.as_str() {
            "module" => modules.notes.push(format!("`{}`: described by its own page, `pypi:{}`", e.symbol, e.symbol)),
            "class" => {
                let bases: Vec<String> = e.bases.iter().flatten().cloned().collect();
                let title = if bases.is_empty() { format!("class {}.{}", module, e.name) } else { format!("class {}.{}({})", module, e.name, bases.join(", ")) };
                classes.push(Section { title, doc: e.doc, items: vec![], notes: vec![] });
            }
            "constant" => constants.items.push(Item {
                signature: format!("{}.{}: {} = {}", module, e.name, e.returns.as_deref().unwrap_or("object"), e.value.as_deref().unwrap_or("...")),
                doc: e.doc,
                decl: None,
                notes: vec![],
            }),
            "alias" => modules.notes.push(format!("`{}.{}` is `{}`, described above", module, e.name, e.value.as_deref().unwrap_or("?"))),
            _ => {
                let item = callable(&module, &e);
                let class = e.name.split('.').next().unwrap_or("");
                match e.kind.as_str() {
                    "function" => functions.items.push(item),
                    _ => match classes.iter_mut().rev().find(|s| s.title.starts_with(&format!("class {module}.{class}"))) {
                        Some(s) => s.items.push(item),
                        None => functions.items.push(item),
                    },
                }
            }
        }
    }
    if !constants.items.is_empty() {
        constants.notes.push("a module attribute is not a call: a program reads one with `\"py:getattr\"` on the module, or through a function of the package that returns it".into());
    }
    let mut sections = vec![functions];
    sections.extend(classes);
    sections.push(constants);
    sections.push(modules);
    let source = format!("the {}, imported in the VM's build sandbox on CPython {}", p.source, p.python);
    Description { registry: "pypi", name: p.name, version: p.version, source, doc: p.doc, sections }
}

fn callable(module: &str, e: &Entry) -> Item {
    let params = e.params.as_deref();
    let signature = match params {
        Some(ps) => format!("{}({}){}", py_name(module, e), show_params(ps), e.returns.as_ref().map(|r| format!(" -> {r}")).unwrap_or_default()),
        None => format!("{}(...)", py_name(module, e)),
    };
    let mut notes = vec![];
    if let Some(s) = &e.signature {
        if s.starts_with("stub") {
            notes.push(format!("types from the {s}"));
        }
    }
    let Some(params) = params else {
        notes.push("no signature: neither `inspect` nor a stub gives one, so its documentation says how it is called".into());
        return Item { signature, doc: e.doc.clone(), decl: None, notes };
    };
    let name_parts: Vec<&str> = e.name.split('.').collect();
    let name = match e.kind.as_str() {
        "constructor" => format!("{}-new", cinch_name(&name_parts)),
        _ => cinch_name(&name_parts),
    };
    let mut slots = vec![];
    let mut keywords = vec![];
    // Bound by position: the object a method or property is called on, then each parameter a
    // caller must give; then by the symbol's list, each parameter with a default and every
    // keyword-only one (a caller leaves one to its default with `omit`), `*` and `**`.
    if matches!(e.kind.as_str(), "method" | "property") {
        let class = name_parts.first().copied().unwrap_or("");
        slots.push(Slot::carried("self", class.into(), "Held", format!("the `{class}` it is called on")));
    }
    // `inspect` leaves `self` out of a class's and a class method's signature, and keeps it in
    // a method's, read from the class's own namespace.
    let mut rest = params.iter();
    if matches!(e.kind.as_str(), "method") {
        rest.next(); // `self`, already the first slot
    }
    let mut positional_default = false;
    for p in rest {
        let given = p.annotation.clone().unwrap_or_else(|| "(no annotation)".into());
        let slot = param(&p.name, p.annotation.as_deref(), given.clone());
        match p.kind.as_str() {
            "var_positional" => {
                keywords.push("*".to_owned());
                slots.push(Slot::carried(&format!("*{}", p.name), given, "Held", "a sequence spread as positional arguments: a list or tuple (`py-list-*`, `py-tuple`), or `omit`"));
            }
            "var_keyword" => {
                keywords.push("**".to_owned());
                slots.push(Slot::carried(&format!("**{}", p.name), given, "Held", "a mapping spread as keywords: `kwargs` and `kw-*`, or `omit`"));
            }
            "keyword_only" => {
                keywords.push(format!("{}=", p.name));
                slots.push(with_default(slot, p.default.as_deref()));
            }
            "positional_or_keyword" if p.default.is_some() || !keywords.is_empty() => {
                keywords.push(format!("{}=", p.name));
                slots.push(with_default(slot, p.default.as_deref()));
            }
            _ => {
                if p.default.is_some() {
                    positional_default = true;
                }
                slots.push(slot);
            }
        }
    }
    if positional_default {
        notes.push("a positional-only parameter with a default is given a value: `omit` is refused in a positional place".into());
    }
    let base = e.symbol.clone();
    let symbol = if keywords.is_empty() { format!("py:{base}") } else { format!("py:{base}({})", keywords.join(", ")) };
    let result = if e.kind == "constructor" {
        Slot::carried("", name_parts[0].into(), "Held", format!("the new `{}`, held", name_parts[0]))
    } else {
        result(e.returns.as_deref())
    };
    Item { signature, doc: e.doc.clone(), decl: Some(Decl { symbol, name, params: slots, result }), notes }
}

fn with_default(mut s: Slot, default: Option<&str>) -> Slot {
    if let (Some(d), Some(t)) = (default, s.cinch) {
        s.how = if t == "Held" {
            format!("{}; `omit` for its default, `{d}`", s.how)
        } else {
            // `omit` is a `Held`, so a keyword declared as a scalar is always given.
            format!("{}; always given: declared `Held` instead, `omit` leaves it to its default, `{d}`", s.how)
        };
    }
    s
}

fn py_name(module: &str, e: &Entry) -> String {
    match e.kind.as_str() {
        "function" | "constructor" => format!("{module}.{}", e.name),
        "property" => format!("{}  (property)", e.name),
        _ => e.name.clone(),
    }
}

fn show_params(ps: &[Param]) -> String {
    let mut out = vec![];
    let mut star = false;
    let mut slash = false;
    for (i, p) in ps.iter().enumerate() {
        if p.kind == "keyword_only" && !star {
            out.push("*".to_owned());
            star = true;
        }
        let ann = p.annotation.as_ref().map(|a| format!(": {a}")).unwrap_or_default();
        let def = p.default.as_ref().map(|d| if ann.is_empty() { format!("={d}") } else { format!(" = {d}") }).unwrap_or_default();
        let prefix = match p.kind.as_str() {
            "var_positional" => {
                star = true;
                "*"
            }
            "var_keyword" => "**",
            _ => "",
        };
        out.push(format!("{prefix}{}{ann}{def}", p.name));
        if p.kind == "positional_only" && ps.get(i + 1).is_none_or(|n| n.kind != "positional_only") && !slash {
            out.push("/".to_owned());
            slash = true;
        }
    }
    out.join(", ")
}

/// An annotation, parsed: `int | None`, `Optional[list[str]]`, `"Version"`.
#[derive(Debug, PartialEq)]
pub enum Ann {
    Name(String, Vec<Ann>),
    Union(Vec<Ann>),
    None,
    /// `...`, or a `Callable`'s parameter list.
    Other,
}

pub fn parse(text: &str) -> Ann {
    let tokens = tokens(text);
    let mut at = 0;
    let a = union(&tokens, &mut at);
    if at == tokens.len() { a } else { Ann::Other }
}

fn tokens(text: &str) -> Vec<String> {
    let mut out = vec![];
    let mut chars = text.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c == '\'' || c == '"' {
            // A forward reference, `"Version"`: its text is the annotation.
            chars.next();
            let inner: String = chars.by_ref().take_while(|&x| x != c).collect();
            out.push("(".into());
            out.extend(tokens(&inner));
            out.push(")".into());
        } else if c.is_alphanumeric() || c == '_' || c == '.' {
            let mut w = String::new();
            while let Some(&x) = chars.peek() {
                if x.is_alphanumeric() || x == '_' || x == '.' {
                    w.push(x);
                    chars.next();
                } else {
                    break;
                }
            }
            out.push(w);
        } else {
            out.push(c.to_string());
            chars.next();
        }
    }
    out
}

fn union(t: &[String], at: &mut usize) -> Ann {
    let mut parts = vec![atom(t, at)];
    while t.get(*at).is_some_and(|x| x == "|") {
        *at += 1;
        parts.push(atom(t, at));
    }
    if parts.len() == 1 { parts.remove(0) } else { Ann::Union(parts) }
}

fn atom(t: &[String], at: &mut usize) -> Ann {
    let Some(word) = t.get(*at).cloned() else { return Ann::Other };
    *at += 1;
    match word.as_str() {
        "(" => {
            let a = union(t, at);
            if t.get(*at).is_some_and(|x| x == ")") {
                *at += 1;
            }
            a
        }
        "[" => {
            // A Callable's parameter list.
            let mut depth = 1;
            while let Some(x) = t.get(*at) {
                *at += 1;
                depth += match x.as_str() {
                    "[" => 1,
                    "]" => -1,
                    _ => 0,
                };
                if depth == 0 {
                    break;
                }
            }
            Ann::Other
        }
        "None" | "NoneType" => Ann::None,
        "..." => Ann::Other,
        w if w.chars().all(|c| c == '.') => Ann::Other,
        _ => {
            let mut args = vec![];
            if t.get(*at).is_some_and(|x| x == "[") {
                *at += 1;
                loop {
                    args.push(union(t, at));
                    match t.get(*at).map(String::as_str) {
                        Some(",") => *at += 1,
                        Some("]") => {
                            *at += 1;
                            break;
                        }
                        _ => break,
                    }
                }
            }
            let base = word.rsplit('.').next().unwrap_or(&word).to_owned();
            match base.as_str() {
                "Optional" if args.len() == 1 => Ann::Union(vec![args.remove(0), Ann::None]),
                "Union" => Ann::Union(args),
                _ => Ann::Name(base, args),
            }
        }
    }
}

/// The annotation with `None` taken out, and whether it was there.
fn optional(a: Ann) -> (Ann, bool) {
    match a {
        Ann::Union(parts) => {
            let had = parts.iter().any(|p| *p == Ann::None);
            let mut rest: Vec<Ann> = parts.into_iter().filter(|p| *p != Ann::None).collect();
            (if rest.len() == 1 { rest.remove(0) } else { Ann::Union(rest) }, had)
        }
        a => (a, false),
    }
}

fn param(name: &str, annotation: Option<&str>, given: String) -> Slot {
    let Some(text) = annotation else {
        return Slot::carried(name, given, "Held", "any object");
    };
    let (a, none) = optional(parse(text));
    let or_none = if none { ", or `held-none`" } else { "" };
    match &a {
        Ann::Name(n, args) => match n.as_str() {
            "int" if !none => Slot::carried(name, given, "I64", "an integer"),
            "float" if !none => Slot::carried(name, given, "F64", "a float"),
            "int" => Slot::carried(name, given, "Held", "`py-int`, or `held-none`"),
            "float" => Slot::carried(name, given, "Held", "`py-float`, or `held-none`"),
            "bool" => Slot::carried(name, given, "Held", format!("`py-bool True`{or_none}")),
            "str" | "LiteralString" => Slot::carried(name, given, "Held", format!("lend text, `with-text`{or_none}")),
            "bytes" | "bytearray" | "Buffer" | "ReadableBuffer" | "memoryview" => Slot::carried(name, given, "Held", format!("lend bytes, `with-bytes`{or_none}")),
            "PathLike" | "Path" | "StrPath" | "PurePath" => Slot::carried(name, given, "Held", format!("lend text as a path, `with-text`{or_none}")),
            "list" | "List" | "Sequence" | "Iterable" | "Collection" | "MutableSequence" | "set" | "Set" | "frozenset" | "AbstractSet" => {
                let of = match args.first() {
                    Some(Ann::Name(e, _)) if e == "int" => "`py-list-i64 [...]`",
                    Some(Ann::Name(e, _)) if e == "float" => "`py-list-f64 [...]`",
                    Some(Ann::Name(e, _)) if e == "str" => "`py-list-text [...]`",
                    _ => "`py-list-held` of objects (untested), or a call's result",
                };
                Slot::carried(name, given, "Held", format!("{of}{or_none}"))
            }
            "tuple" | "Tuple" => Slot::carried(name, given, "Held", format!("`py-tuple` of a list{or_none}")),
            "dict" | "Dict" | "Mapping" | "MutableMapping" => Slot::carried(name, given, "Held", format!("`kwargs` and `kw-*` for `str` keys{or_none}")),
            "Callable" => Slot::not(name, given, "a callback; nearest, a function of the package that takes the whole thing held"),
            "Iterator" | "Generator" | "AsyncIterator" => Slot::carried(name, given, "Held", format!("an iterator a call returned, or a list (`py-list-*`){or_none}")),
            "Any" | "object" => Slot::carried(name, given, "Held", format!("any object{or_none}")),
            "type" | "Type" => Slot::carried(name, given, "Held", format!("the class, a `\"py:...\"` import of it read as `Held`{or_none}")),
            _ => Slot::carried(name, given, "Held", format!("a `{n}`: a call's result (its constructor, or a parse){or_none}")),
        },
        Ann::Union(parts) if parts.iter().any(|p| matches!(p, Ann::Name(n, _) if n == "Callable")) => {
            Slot::not(name, given, "a callback; nearest, a function of the package that takes the whole thing held")
        }
        Ann::Union(_) => Slot::carried(name, given, "Held", format!("any of these, held{or_none}")),
        Ann::None => Slot::carried(name, given, "Held", "`held-none`"),
        Ann::Other => Slot::carried(name, given, "Held", "held"),
    }
}

fn result(annotation: Option<&str>) -> Slot {
    let Some(text) = annotation else {
        return Slot::carried("", "(no annotation)".into(), "Held", "held");
    };
    let given = text.to_owned();
    let (a, none) = optional(parse(text));
    match &a {
        Ann::None => Slot::carried("", given, "Unit", "dropped"),
        Ann::Name(n, _) => match n.as_str() {
            "int" => Slot::carried("", given, "I64", if none { "`None` is the failure value" } else { "taken modulo 2^64" }),
            "float" => Slot::carried("", given, "F64", if none { "`None` is the failure value (NaN)" } else { "the value" }),
            "bool" => Slot::carried("", given, "I64", "1 or 0"),
            "NoReturn" | "Never" => Slot::carried("", given, "Unit", "it never returns"),
            "str" | "LiteralString" => Slot::carried("", given, "Held", if none { "`held-text`; `py-is-none` for `None`" } else { "`held-text`" }),
            "bytes" | "bytearray" => Slot::carried("", given, "Held", "`held-bytes`"),
            "list" | "List" | "tuple" | "Tuple" | "Sequence" => Slot::carried("", given, "Held", "`py-len`, `py-item-i64`, `py-item-f64`, `py-item`"),
            "dict" | "Dict" | "Mapping" => Slot::carried("", given, "Held", "`py-key d \"k\"`"),
            "Iterator" | "Generator" | "Iterable" => Slot::carried("", given, "Held", "an iterator: `\"py:next\"` takes each item"),
            _ => Slot::carried("", given, "Held", if none { "held; `py-is-none` for `None`" } else { "held: pass it to the next call, `release` it when done" }),
        },
        _ => Slot::carried("", given, "Held", "held"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annotations() {
        assert_eq!(parse("int"), Ann::Name("int".into(), vec![]));
        assert_eq!(parse("int | None"), Ann::Union(vec![Ann::Name("int".into(), vec![]), Ann::None]));
        assert_eq!(parse("typing.Optional[str]"), Ann::Union(vec![Ann::Name("str".into(), vec![]), Ann::None]));
        assert_eq!(parse("'Version'"), Ann::Name("Version".into(), vec![]));
        assert_eq!(parse("Callable[[int], str]"), Ann::Name("Callable".into(), vec![Ann::Other, Ann::Name("str".into(), vec![])]));
        assert!(matches!(parse("dict[str, int | float]"), Ann::Name(ref d, ref a) if d == "dict" && a.len() == 2));
    }

    #[test]
    fn slots() {
        assert_eq!(param("n", Some("int"), "int".into()).cinch, Some("I64"));
        assert_eq!(param("n", Some("int | None"), "".into()).cinch, Some("Held"));
        assert_eq!(param("s", Some("str"), "".into()).cinch, Some("Held"));
        assert_eq!(param("f", Some("Callable[[int], int]"), "".into()).cinch, None);
        assert_eq!(param("f", Some("typing.Callable[..., object] | None"), "".into()).cinch, None);
        assert_eq!(result(Some("int")).cinch, Some("I64"));
        assert_eq!(result(Some("None")).cinch, Some("Unit"));
        assert_eq!(result(Some("str")).cinch, Some("Held"));
        assert_eq!(result(Some("bool")).cinch, Some("I64"));
    }

    #[test]
    fn keywords_bind_after_positionals() {
        let e = Entry {
            kind: "function".into(),
            name: "dumps".into(),
            symbol: "json.dumps".into(),
            params: Some(vec![
                Param { name: "obj".into(), kind: "positional_or_keyword".into(), annotation: None, default: None },
                Param { name: "indent".into(), kind: "keyword_only".into(), annotation: None, default: Some("None".into()) },
                Param { name: "kw".into(), kind: "var_keyword".into(), annotation: None, default: None },
            ]),
            returns: None,
            signature: Some("inspect".into()),
            doc: None,
            value: None,
            bases: vec![],
        };
        let item = callable("json", &e);
        assert_eq!(item.decl.unwrap().line(), "foreign import ccall \"py:json.dumps(indent=, **)\" dumps: Held -> Held -> Held -> [IO] Held");
    }
}
