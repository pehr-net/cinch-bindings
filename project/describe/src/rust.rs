//! A crate's API from rustdoc's JSON, as docs.rs serves it, read through `rustdoc-types` at
//! the format it was built for. Every public item reachable from the crate root, by the path
//! a user names it by, each function with the declaration the `crates` route calls it with.
use crate::model::{cinch_name, Decl, Description, Item, Section, Slot};
use rustdoc_types::{
    Crate, GenericArg, GenericArgs, GenericBound, GenericParamDefKind, Generics, Id, Impl, ItemEnum, Path, Term, Type,
    Visibility, WherePredicate,
};
use std::collections::{BTreeMap, HashSet};
use std::io::Read;

/// The largest rustdoc JSON read, decompressed: a crate's whole documentation, far past any
/// real one, and a bound on what a crafted file can make the decoder allocate.
const LIMIT: u64 = 1 << 30;

/// The JSON's bytes: zstd-compressed as docs.rs serves them (by their magic), or plain.
pub fn load(bytes: &[u8]) -> Result<Crate, String> {
    let json = if bytes.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
        let decoder = ruzstd::decoding::StreamingDecoder::new(bytes).map_err(|e| format!("zstd: {e}"))?;
        let mut out = vec![];
        decoder.take(LIMIT + 1).read_to_end(&mut out).map_err(|e| format!("zstd: {e}"))?;
        if out.len() as u64 > LIMIT {
            return Err(format!("rustdoc JSON over {} MB", LIMIT >> 20));
        }
        out
    } else {
        bytes.to_vec()
    };
    // The format is checked before the whole document is typed, so a newer one is named as
    // such rather than as whichever field first fails to parse.
    #[derive(serde::Deserialize)]
    struct Head {
        format_version: u32,
    }
    let head: Head = serde_json::from_slice(&json).map_err(|e| format!("not rustdoc JSON: {e}"))?;
    if head.format_version != rustdoc_types::FORMAT_VERSION {
        return Err(format!(
            "rustdoc JSON format {}, and this build reads format {} (rustdoc-types {}): move the pin in project/describe/Cargo.toml",
            head.format_version,
            rustdoc_types::FORMAT_VERSION,
            "=0.61.0"
        ));
    }
    serde_json::from_slice(&json).map_err(|e| format!("rustdoc JSON: {e}"))
}

pub fn describe(krate: &Crate, name: &str) -> Description {
    let version = krate.crate_version.clone().unwrap_or_else(|| "unknown".into());
    let root = &krate.index[&krate.root];
    let crate_name = root.name.clone().unwrap_or_else(|| name.replace('-', "_"));
    let mut w = Walk { krate, seen: HashSet::new(), found: vec![], implementors: BTreeMap::new() };
    w.module(&krate.root, &[crate_name.clone()]);
    // Public paths of the crate's own types and traits, for a trait impl's `<T as Trait>`.
    let mut paths = BTreeMap::new();
    for (path, id) in &w.found {
        paths.entry(*id).or_insert_with(|| path.clone());
    }
    // Each trait of the crate's own, with the public paths of the crate's types implementing it:
    // a generic bounded by the trait is pinned to the first of them.
    let mut implementors: BTreeMap<Id, Vec<String>> = BTreeMap::new();
    // The implementor a crate's own constants hold comes first (base64's `STANDARD` is a
    // `GeneralPurpose`): it is the one the crate means a user to reach for.
    let mut held: BTreeMap<Id, usize> = BTreeMap::new();
    for (_, id) in &w.found {
        if let ItemEnum::Constant { type_: Type::ResolvedPath(p), .. } | ItemEnum::Static(rustdoc_types::Static { type_: Type::ResolvedPath(p), .. }) = &krate.index[id].inner {
            *held.entry(p.id).or_default() += 1;
        }
    }
    for (_, id) in &w.found {
        if let ItemEnum::Trait(t) = &krate.index[id].inner {
            let mut found: Vec<(usize, String)> = t
                .implementations
                .iter()
                .filter_map(|i| match &krate.index.get(i)?.inner {
                    ItemEnum::Impl(Impl { for_: Type::ResolvedPath(p), .. }) => {
                        Some((usize::MAX - held.get(&p.id).copied().unwrap_or(0), paths.get(&p.id).map(|v| v.join("::")).unwrap_or_else(|| p.path.clone())))
                    }
                    _ => None,
                })
                .collect();
            found.sort();
            let mut names: Vec<String> = found.into_iter().map(|(_, n)| n).collect();
            let mut seen = HashSet::new();
            names.retain(|n| seen.insert(n.clone()));
            implementors.insert(*id, names);
        }
    }
    w.implementors = implementors;
    let mut functions = Section::new("Functions");
    let mut constants = Section::new("Constants and statics");
    let mut other = Section::new("Macros, type aliases and modules");
    let mut types = vec![];
    for (path, id) in &w.found {
        let item = &krate.index[id];
        let joined = path.join("::");
        match &item.inner {
            ItemEnum::Function(f) => {
                let parts: Vec<&str> = path[1..].iter().map(|s| s.as_str()).collect();
                functions.items.push(function(&w.env(None), &joined, &cinch_name(&parts[parts.len() - 1..]), item.docs.clone(), f, None, &item.deprecation));
            }
            ItemEnum::Struct(_) | ItemEnum::Enum(_) | ItemEnum::Union(_) => types.push(w.type_section(path, id, &paths)),
            ItemEnum::Trait(t) => types.push(w.trait_section(path, id, t)),
            ItemEnum::Constant { type_, const_ } => constants.items.push(Item {
                signature: format!("pub const {joined}: {} = {}", show(type_), const_.value.as_deref().unwrap_or(&const_.expr)),
                doc: item.docs.clone(),
                decl: None,
                notes: vec![],
            }),
            ItemEnum::Static(s) => constants.items.push(Item {
                signature: format!("pub static {joined}: {}", show(&s.type_)),
                doc: item.docs.clone(),
                decl: None,
                notes: vec![],
            }),
            ItemEnum::Macro(_) | ItemEnum::ProcMacro(_) => other.notes.push(format!("macro `{joined}!`: a macro expands in Rust source, so no route calls it")),
            ItemEnum::TypeAlias(t) => other.notes.push(format!("type `{joined}` = `{}`", show(&t.type_))),
            ItemEnum::Module(_) => other.notes.push(format!("module `{joined}`")),
            _ => {}
        }
    }
    if !constants.items.is_empty() {
        constants.notes.push(constant_note());
    }
    let mut sections = vec![functions];
    sections.extend(types);
    sections.push(constants);
    sections.push(other);
    let source = format!("docs.rs's rustdoc JSON (format {}, target {})", krate.format_version, krate.target.triple);
    Description { registry: "crates", name: crate_name, version, source, doc: root.docs.clone(), sections }
}

fn constant_note() -> String {
    "a constant or static is not a call, and no route reads one yet, so a program reaches its value through a function of the crate that returns it".into()
}

impl Section {
    fn new(title: &str) -> Section {
        Section { title: title.into(), doc: None, items: vec![], notes: vec![] }
    }
}

struct Walk<'a> {
    krate: &'a Crate,
    /// The crate's types implementing each of its traits, by public path.
    implementors: BTreeMap<Id, Vec<String>>,
    seen: HashSet<(Id, String)>,
    /// Each public item by the path it is reached at: a re-export at its re-exported path.
    found: Vec<(Vec<String>, Id)>,
}

impl Walk<'_> {
    fn module(&mut self, id: &Id, path: &[String]) {
        let Some(ItemEnum::Module(m)) = self.krate.index.get(id).map(|i| &i.inner) else { return };
        for child in &m.items {
            self.item(child, path, None);
        }
    }

    fn item(&mut self, id: &Id, path: &[String], rename: Option<&str>) {
        let Some(item) = self.krate.index.get(id) else { return };
        if !matches!(item.visibility, Visibility::Public) {
            return;
        }
        if let ItemEnum::Use(u) = &item.inner {
            let Some(target) = &u.id else { return };
            if u.is_glob {
                self.module(target, path);
            } else {
                self.item(target, path, Some(&u.name));
            }
            return;
        }
        let Some(name) = rename.map(str::to_owned).or_else(|| item.name.clone()) else { return };
        let mut here = path.to_vec();
        here.push(name);
        if !self.seen.insert((*id, here.join("::"))) {
            return;
        }
        // A type re-exported at two paths is described once, at the shorter.
        if !matches!(item.inner, ItemEnum::Module(_)) {
            if let Some(i) = self.found.iter().position(|(_, f)| f == id) {
                if self.found[i].0.len() > here.len() {
                    self.found[i].0 = here;
                }
                return;
            }
        }
        if let ItemEnum::Module(_) = item.inner {
            self.found.push((here.clone(), *id));
            self.module(id, &here);
        } else {
            self.found.push((here, *id));
        }
    }

    fn type_section(&self, path: &[String], id: &Id, paths: &BTreeMap<Id, Vec<String>>) -> Section {
        let item = &self.krate.index[id];
        let (kind, impls, generics) = match &item.inner {
            ItemEnum::Struct(s) => ("struct", &s.impls, &s.generics),
            ItemEnum::Enum(e) => ("enum", &e.impls, &e.generics),
            ItemEnum::Union(u) => ("union", &u.impls, &u.generics),
            _ => unreachable!(),
        };
        let joined = path.join("::");
        let mut s = Section::new(&format!("{kind} {joined}{}", show_params(generics)));
        s.doc = item.docs.clone();
        if let ItemEnum::Enum(e) = &item.inner {
            let names: Vec<String> = e.variants.iter().filter_map(|v| self.krate.index.get(v)?.name.clone()).collect();
            if !names.is_empty() {
                s.notes.push(format!("variants: {}", names.join(", ")));
            }
        }
        if let ItemEnum::Struct(st) = &item.inner {
            if let rustdoc_types::StructKind::Plain { fields, .. } = &st.kind {
                let public: Vec<String> = fields
                    .iter()
                    .filter_map(|f| self.krate.index.get(f))
                    .filter(|f| matches!(f.visibility, Visibility::Public))
                    .filter_map(|f| match &f.inner {
                        ItemEnum::StructField(t) => Some(format!("`{}: {}`", f.name.as_deref().unwrap_or("_"), show(t))),
                        _ => None,
                    })
                    .collect();
                if !public.is_empty() {
                    s.notes.push(format!(
                        "public fields: {}; a field is read through a function, since no route reads a field yet",
                        public.join(", ")
                    ));
                }
            }
        }
        let type_name = path.last().cloned().unwrap_or_default();
        let mut derived = vec![];
        let mut traits = vec![];
        for impl_id in impls {
            let Some(impl_item) = self.krate.index.get(impl_id) else { continue };
            let ItemEnum::Impl(imp) = &impl_item.inner else { continue };
            // rustdoc lists, among a type's impls, others' impls that name it (`FromIterator<T>`
            // for a collection of it); each is described under its own type.
            let ours = matches!(&imp.for_, Type::ResolvedPath(p) if p.id == *id);
            if imp.is_synthetic || imp.blanket_impl.is_some() || imp.is_negative || !ours {
                continue;
            }
            let Some(tr) = &imp.trait_ else {
                for m in &imp.items {
                    let mname = self.krate.index[m].name.clone().unwrap_or_default();
                    self.method(&mut s, m, &joined, &[&type_name, &mname], imp, true, &joined);
                }
                continue;
            };
            let tname = format!("{}{}", trait_path(self.krate, tr, paths), trait_args(tr));
            if impl_item.attrs.iter().any(|a| matches!(a, rustdoc_types::Attribute::AutomaticallyDerived)) {
                derived.push(short(&tr.path).to_owned());
                continue;
            }
            match short(&tr.path) {
                // Formatting takes a `Formatter` no program can make; `ToString`, which every
                // `Display` type has, gives the text.
                "Display" => {
                    traits.push(tname.clone());
                    s.items.push(to_string(&joined, &type_name));
                    continue;
                }
                // rustc refuses a call of `Drop::drop`.
                "Debug" | "Drop" => {
                    traits.push(tname);
                    continue;
                }
                _ => {}
            }
            // The crate's own trait has its own section, with every method a type gets from it.
            if paths.contains_key(&tr.id) {
                traits.push(format!("{tname} (its section below)"));
                continue;
            }
            traits.push(tname.clone());
            for m in &imp.items {
                let mname = self.krate.index[m].name.clone().unwrap_or_default();
                self.method(&mut s, m, &format!("<{joined} as {tname}>"), &[&type_name, &mname], imp, false, &joined);
            }
        }
        if !derived.is_empty() {
            s.notes.push(format!("derives {}", derived.join(", ")));
        }
        if !traits.is_empty() {
            s.notes.push(format!("implements {}", traits.join(", ")));
        }
        s
    }

    fn env(&self, self_name: Option<String>) -> Env<'_> {
        Env { implementors: &self.implementors, self_name }
    }

    #[allow(clippy::too_many_arguments)]
    fn method(&self, s: &mut Section, id: &Id, owner: &str, name: &[&str], imp: &Impl, inherent: bool, self_name: &str) {
        let Some(m) = self.krate.index.get(id) else { return };
        if inherent && !matches!(m.visibility, Visibility::Public) {
            return;
        }
        let ItemEnum::Function(f) = &m.inner else { return };
        let mname = m.name.clone().unwrap_or_default();
        s.items.push(function(&self.env(Some(self_name.to_owned())), &format!("{owner}::{mname}"), &cinch_name(name), m.docs.clone(), f, Some(imp), &m.deprecation));
    }

    fn trait_section(&self, path: &[String], id: &Id, t: &rustdoc_types::Trait) -> Section {
        let item = &self.krate.index[id];
        let joined = path.join("::");
        let mut s = Section::new(&format!("trait {joined}{}", show_params(&t.generics)));
        s.doc = item.docs.clone();
        // The trait's functions are called on a type that implements it; the crate's own first
        // implementor stands in for Self, so each declaration is one a program could write.
        let implementors = self.implementors.get(id).cloned().unwrap_or_default();
        if !implementors.is_empty() {
            s.notes.push(format!("implemented here by {}", implementors.iter().map(|i| format!("`{i}`")).collect::<Vec<_>>().join(", ")));
        }
        let self_ty = implementors.first().cloned();
        for m in &t.items {
            let Some(mi) = self.krate.index.get(m) else { continue };
            let ItemEnum::Function(f) = &mi.inner else { continue };
            let mname = mi.name.clone().unwrap_or_default();
            let owner = match &self_ty {
                Some(ty) => format!("<{ty} as {joined}>"),
                None => format!("<_ as {joined}>"),
            };
            let tail = self_ty.as_deref().and_then(|t| t.rsplit("::").next()).unwrap_or("");
            let it = function(&self.env(self_ty.clone()), &format!("{owner}::{mname}"), &cinch_name(&[tail, &mname]), mi.docs.clone(), f, None, &mi.deprecation);
            s.items.push(it);
        }
        match &self_ty {
            None => s.notes.push("no type implements the trait here: each declaration names the implementing type in place of `_`".into()),
            Some(t) if implementors.len() > 1 => s.notes.push(format!("each declaration is shown for `{t}`; any implementor goes in its place")),
            _ => {}
        }
        s
    }
}

/// A trait's path as a program names it: the crate's own public path, or for the standard
/// library's traits the path std re-exports them at (rustdoc gives their defining module,
/// which is often private: `core::str::traits::FromStr`).
fn trait_path(krate: &Crate, tr: &Path, paths: &BTreeMap<Id, Vec<String>>) -> String {
    if let Some(p) = paths.get(&tr.id) {
        return p.join("::");
    }
    let def = krate.paths.get(&tr.id).map(|s| s.path.clone()).unwrap_or_default();
    let last = def.last().cloned().unwrap_or_else(|| short(&tr.path).to_owned());
    const STD: &[(&str, &str)] = &[
        ("FromStr", "std::str::FromStr"),
        ("Display", "std::fmt::Display"),
        ("Debug", "std::fmt::Debug"),
        ("Error", "std::error::Error"),
        ("Hash", "std::hash::Hash"),
        ("Deref", "std::ops::Deref"),
        ("Index", "std::ops::Index"),
        ("Add", "std::ops::Add"),
        ("Sub", "std::ops::Sub"),
        ("Read", "std::io::Read"),
        ("Write", "std::io::Write"),
        ("BufRead", "std::io::BufRead"),
        ("Borrow", "std::borrow::Borrow"),
        ("FromIterator", "std::iter::FromIterator"),
    ];
    match def.first().map(String::as_str) {
        Some("core" | "alloc" | "std") => STD
            .iter()
            .find(|(n, _)| *n == last)
            .map(|(_, p)| (*p).to_owned())
            // The prelude's traits need no path: From, Default, Clone, PartialEq, Iterator...
            .unwrap_or(last),
        Some(_) => def.join("::"),
        None => tr.path.clone(),
    }
}

/// A trait's type arguments as a symbol names them, lifetimes left out: `From<u8>`.
fn trait_args(tr: &Path) -> String {
    match tr.args.as_deref() {
        Some(GenericArgs::AngleBracketed { args, .. }) => {
            let types: Vec<String> = args.iter().filter_map(|a| match a {
                GenericArg::Type(t) => Some(show(t)),
                GenericArg::Const(c) => Some(c.expr.clone()),
                _ => None,
            }).collect();
            if types.is_empty() { String::new() } else { format!("<{}>", types.join(", ")) }
        }
        _ => String::new(),
    }
}

/// `to_string`, which a `Display` type has through the standard library's blanket impl.
fn to_string(joined: &str, type_name: &str) -> Item {
    Item {
        signature: "pub fn to_string(&self) -> String".into(),
        doc: None,
        decl: Some(Decl {
            symbol: format!("<{joined} as ToString>::to_string"),
            name: cinch_name(&[type_name, "to_string"]),
            params: vec![Slot::carried("self", "&self".into(), "Held", format!("lent: a `{type_name}` a call returned"))],
            result: Slot::carried("", "String".into(), "Held", "`held-text`"),
        }),
        notes: vec!["the type is `Display`, so `ToString` gives its text".into()],
    }
}

fn short(path: &str) -> &str {
    path.rsplit("::").next().unwrap_or(path)
}

/// One function: its signature as Rust writes it and the declaration that calls it.
/// What a function's declaration is read against: the crate's traits' implementors and the
/// type `Self` is.
struct Env<'a> {
    implementors: &'a BTreeMap<Id, Vec<String>>,
    self_name: Option<String>,
}

fn function(
    env: &Env<'_>,
    symbol: &str,
    name: &str,
    doc: Option<String>,
    f: &rustdoc_types::Function,
    imp: Option<&Impl>,
    deprecation: &Option<rustdoc_types::Deprecation>,
) -> Item {
    let fname = symbol.rsplit("::").next().unwrap_or(symbol);
    let params: Vec<String> = f.sig.inputs.iter().map(|(n, t)| if n == "self" { show_self(t) } else { format!("{n}: {}", show(t)) }).collect();
    let output = f.sig.output.as_ref().map(|t| format!(" -> {}", show(t))).unwrap_or_default();
    let header = format!(
        "{}{}{}",
        if f.header.is_const { "const " } else { "" },
        if f.header.is_async { "async " } else { "" },
        if f.header.is_unsafe { "unsafe " } else { "" }
    );
    let wheres = show_where(&f.generics);
    let signature = format!("pub {header}fn {fname}{}({}){output}{wheres}", show_params(&f.generics), params.join(", "));
    let mut notes = vec![];
    if let Some(d) = deprecation {
        notes.push(format!("deprecated{}{}", d.since.as_deref().map(|s| format!(" since {s}")).unwrap_or_default(), d.note.as_deref().map(|n| format!(": {n}")).unwrap_or_default()));
    }
    if f.header.is_unsafe {
        notes.push("an `unsafe` function: rustc refuses the route's call, so it is called through a safe function of a crate".into());
        return Item { signature, doc, decl: None, notes };
    }
    if f.header.is_async {
        notes.push("an `async` function: no route awaits a future yet".into());
        return Item { signature, doc, decl: None, notes };
    }
    let mut ctx = Ctx { generics: vec![&f.generics], self_given: env.self_name.clone(), implementors: env.implementors };
    if let Some(i) = imp {
        ctx.generics.push(&i.generics);
    }
    let named: Vec<&str> = f
        .generics
        .params
        .iter()
        .filter(|g| matches!(g.kind, GenericParamDefKind::Type { is_synthetic: false, .. }))
        .map(|g| g.name.as_str())
        .collect();
    let mut slots = vec![];
    let mut pins = vec![];
    for (n, t) in &f.sig.inputs {
        let (slot, pin) = ctx.param(n, t, &named);
        pins.push(pin);
        slots.push(slot);
    }
    let result = ctx.result(f.sig.output.as_ref());
    let mut symbol = symbol.to_owned();
    // A generic a parameter alone names is pinned by the symbol's type list; one only the
    // result names needs the type arguments in the path.
    if pins.iter().any(|p| p.as_deref().is_some_and(|t| t != "_")) {
        let list: Vec<String> = pins.into_iter().map(|p| p.unwrap_or_else(|| "_".into())).collect();
        symbol = format!("{symbol}({})", list.join(", "));
    }
    let unpinned: Vec<&str> = named.iter().copied().filter(|g| !f.sig.inputs.iter().any(|(_, t)| mentions(t, g))).collect();
    if !unpinned.is_empty() {
        notes.push(format!(
            "generic in {}: name {} in the path, `{fname}::<{}>`, as the program needs",
            unpinned.join(", "),
            if unpinned.len() == 1 { "it" } else { "them" },
            unpinned.join(", ")
        ));
    }
    let decl = Decl { symbol, name: name.to_owned(), params: slots, result };
    Item { signature, doc, decl: Some(decl), notes }
}

struct Ctx<'a> {
    generics: Vec<&'a Generics>,
    /// The impl's type, standing for `Self`.
    self_given: Option<String>,
    implementors: &'a BTreeMap<Id, Vec<String>>,
}

const SCALARS: &[(&str, &str)] = &[
    ("i8", "I8"),
    ("i16", "I16"),
    ("i32", "I32"),
    ("i64", "I64"),
    ("u8", "U8"),
    ("u16", "U16"),
    ("u32", "U32"),
    ("u64", "U64"),
    ("isize", "Isize"),
    ("usize", "Usize"),
    ("f32", "F32"),
    ("f64", "F64"),
];

fn scalar(t: &Type) -> Option<&'static str> {
    match t {
        Type::Primitive(p) => SCALARS.iter().find(|(r, _)| r == p).map(|(_, c)| *c).or(match p.as_str() {
            "bool" => Some("I64"),
            "char" => Some("U32"),
            _ => None,
        }),
        _ => None,
    }
}

fn first_arg(p: &Path) -> Option<&Type> {
    match p.args.as_deref()? {
        GenericArgs::AngleBracketed { args, .. } => args.iter().find_map(|a| match a {
            GenericArg::Type(t) => Some(t),
            _ => None,
        }),
        _ => None,
    }
}

impl Ctx<'_> {
    fn bounds(&self, name: &str) -> Vec<&GenericBound> {
        let mut out = vec![];
        for g in &self.generics {
            for p in &g.params {
                if let GenericParamDefKind::Type { bounds, .. } = &p.kind {
                    if p.name == name {
                        out.extend(bounds);
                    }
                }
            }
            for w in &g.where_predicates {
                if let WherePredicate::BoundPredicate { type_: Type::Generic(n), bounds, .. } = w {
                    if n == name {
                        out.extend(bounds);
                    }
                }
            }
        }
        out
    }

    /// The slot a parameter takes, and the Rust type the symbol's list pins it to, if any.
    fn param(&self, name: &str, t: &Type, named: &[&str]) -> (Slot, Option<String>) {
        let given = if name == "self" { show_self(t) } else { show(t) };
        let given = given.trim_start_matches("self: ").to_owned();
        if let Some(c) = scalar(t) {
            let how = match t {
                Type::Primitive(p) if p == "bool" => "0 or 1",
                Type::Primitive(p) if p == "char" => "a Unicode scalar value, else the process stops",
                _ => "a literal or a value of that type; checked",
            };
            return (Slot::carried(name, given, c, how), None);
        }
        let slot = match t {
            Type::Generic(g) if g == "Self" => {
                Slot::carried(name, given, "Given", format!("`g <- give h` of a `{}` a call returned: moved", self.self_name()))
            }
            Type::BorrowedRef { is_mutable, type_, .. } => return self.borrowed(name, given, *is_mutable, type_),
            Type::ResolvedPath(p) => match short(&p.path) {
                "Option" => match first_arg(p) {
                    Some(Type::BorrowedRef { .. }) => Slot::carried(name, given, "Held", "lent as `Some`, or `held-none` for `None`"),
                    _ => Slot::not(name, given, "an `Option<T>` by value; nearest, a function taking `Option<&T>`"),
                },
                "String" => Slot::carried(name, given, "Given", "`give` lent text (`with-text`): moved, as an owned `String`"),
                "PathBuf" => Slot::carried(name, given, "Given", "`give` lent text: moved, as a `PathBuf`"),
                "Vec" if first_arg(p).is_some_and(|a| matches!(a, Type::Primitive(u) if u == "u8")) => {
                    Slot::carried(name, given, "Given", "`give` lent bytes (`with-bytes`): moved, as a `Vec<u8>`")
                }
                "Box" if first_arg(p).is_some_and(|a| matches!(a, Type::DynTrait(_))) => {
                    Slot::not(name, given, "a boxed trait object (a callback, a reader); nearest, a crate function taking the whole thing held")
                }
                _ => Slot::carried(name, given, "Given", "`g <- give h` of a value a call returned: moved"),
            },
            Type::Generic(g) | Type::QualifiedPath { name: g, .. } if named.contains(&g.as_str()) || !self.bounds(g).is_empty() => {
                return self.generic(name, given, &self.bounds(g).into_iter().cloned().collect::<Vec<_>>());
            }
            Type::ImplTrait(bounds) => return self.generic(name, given, bounds),
            Type::Slice(_) => Slot::not(name, given, "a slice by value"),
            Type::Tuple(_) => Slot::not(name, given, "a tuple; nearest, a crate function taking its parts"),
            Type::Array { .. } => Slot::not(name, given, "an array by value"),
            Type::FunctionPointer(_) | Type::DynTrait(_) => Slot::not(name, given, "a callback; nearest, a crate function that takes or returns the whole thing held"),
            Type::RawPointer { .. } => Slot::not(name, given, "a raw pointer"),
            Type::Primitive(p) if p == "i128" || p == "u128" => Slot::not(name, given, "a 128-bit integer"),
            _ => Slot::not(name, given, "a type no route passes yet"),
        };
        (slot, None)
    }

    /// The crate's first type implementing a trait the bounds name, and a note of the others.
    fn implementor(&self, bounds: &[GenericBound]) -> Option<(String, String)> {
        for b in bounds {
            let GenericBound::TraitBound { trait_, .. } = b else { continue };
            let Some(all) = self.implementors.get(&trait_.id) else { continue };
            let first = all.first()?;
            let others = if all.len() > 1 { format!(" (or any `{}`: {})", short(&trait_.path), all[1..].join(", ")) } else { String::new() };
            return Some((first.clone(), others));
        }
        None
    }

    fn self_name(&self) -> String {
        self.self_given.clone().unwrap_or_else(|| "Self".into())
    }

    fn borrowed(&self, name: &str, given: String, mutable: bool, inner: &Type) -> (Slot, Option<String>) {
        let lent = |how: &str| (Slot::carried(name, given.clone(), "Held", how.to_owned()), None);
        match inner {
            Type::Primitive(p) if p == "str" && !mutable => lent("lend text, `with-text \"...\" (\\t -> ...)`"),
            Type::Slice(e) if matches!(&**e, Type::Primitive(u) if u == "u8") && !mutable => lent("lend bytes, `with-bytes b (\\v -> ...)`"),
            Type::Slice(_) => (Slot::not(name, given, "a slice of other than bytes, or a mutable one; nearest, the `Vec` itself, `&Vec<T>`"), None),
            Type::ResolvedPath(p) if short(&p.path) == "Path" => lent("lend text as a path, `with-text`"),
            Type::DynTrait(_) => (Slot::not(name, given, "a trait object (a callback, a writer); nearest, a crate function that takes the whole thing held"), None),
            t if scalar(t).is_some() => lent("a held scalar, `\"std::convert::identity::<i64>\"` of the value"),
            Type::Generic(g) if g == "Self" => lent(&format!("lent: a `{}` a call returned", self.self_name())),
            Type::Generic(g) | Type::QualifiedPath { name: g, .. } => {
                let bounds: Vec<GenericBound> = self.bounds(g).into_iter().cloned().collect();
                if let Some(pin) = as_ref_pin(&bounds) {
                    let pin = pin.trim_start_matches('&').to_owned();
                    return (Slot::carried(name, given, "Held", format!("lent; the symbol's list pins `{g}` to `{pin}`")), Some(format!("&{pin}")));
                }
                if let Some((ty, how)) = self.implementor(&bounds) {
                    return (Slot::carried(name, given, "Held", format!("lent: a `{ty}` a call returned; the symbol's list pins `{g}` to it{how}")), Some(format!("&{ty}")));
                }
                (Slot::carried(name, given, "Held", format!("lent; generic `{g}`: name the type in the symbol's list (`&T`)")), None)
            }
            Type::ImplTrait(_) => (Slot::not(name, given, "a reference to an `impl Trait`; nearest, a crate function naming the type"), None),
            _ => lent(if mutable { "lent mutably: a value a call returned" } else { "lent: a value a call returned" }),
        }
    }

    /// A generic or `impl Trait` parameter: lent as the type its bound names, pinned in the
    /// symbol's list, where the bound says which (`AsRef<[u8]>` is `&[u8]`).
    fn generic(&self, name: &str, given: String, bounds: &[GenericBound]) -> (Slot, Option<String>) {
        let traits: Vec<&str> = bounds
            .iter()
            .filter_map(|b| match b {
                GenericBound::TraitBound { trait_, .. } => Some(short(&trait_.path)),
                _ => None,
            })
            .collect();
        if traits.iter().any(|t| matches!(*t, "Fn" | "FnMut" | "FnOnce")) {
            return (Slot::not(name, given, "a callback; nearest, a crate function that takes or returns the whole thing held"), None);
        }
        if traits.iter().any(|t| matches!(*t, "Iterator" | "IntoIterator")) {
            return (Slot::not(name, given, "an iterator; nearest, the collection itself, held (`&Vec<T>`)"), None);
        }
        if let Some(pin) = as_ref_pin(bounds) {
            let how = match pin.as_str() {
                "&[u8]" => "lend bytes or text (`with-bytes`, `with-text`)",
                "&str" => "lend text, `with-text`",
                _ => "lend text as a path, `with-text`",
            };
            return (Slot::carried(name, given, "Held", format!("{how}; the symbol's list pins it to `{pin}`")), Some(pin));
        }
        if traits.iter().any(|t| matches!(*t, "Into" | "ToString")) {
            return (Slot::carried(name, given, "Given", "`give` lent text; the symbol's list pins it to `String`"), Some("String".into()));
        }
        if let Some((ty, how)) = self.implementor(bounds) {
            return (Slot::carried(name, given, "Given", format!("`give` a `{ty}` a call returned; the symbol's list pins it to `{ty}`{how}")), Some(ty));
        }
        (Slot::carried(name, given, "Given", "a value a call returned; name its type in the symbol's list"), Some("_".into()))
    }

    fn result(&self, t: Option<&Type>) -> Slot {
        let Some(t) = t else { return Slot::carried("", "()".into(), "Unit", "") };
        let given = show(t);
        if let Some(c) = scalar(t) {
            let how = match t {
                Type::Primitive(p) if p == "bool" => "1 or 0",
                Type::Primitive(p) if p == "char" => "its scalar value",
                _ => "checked: one that does not fit stops the process",
            };
            return Slot::carried("", given, c, how);
        }
        match t {
            Type::Tuple(v) if v.is_empty() => Slot::carried("", given, "Unit", ""),
            Type::Tuple(_) => Slot::not("", given, "a tuple; nearest, a crate function returning one part"),
            Type::BorrowedRef { type_, .. } => match &**type_ {
                s if scalar(s).is_some() => Slot::carried("", given, scalar(s).unwrap_or("I64"), "the value"),
                Type::Primitive(p) if p == "str" => Slot::carried("", given, "Held", "copied as a `String`: `held-text`, `held-bytes`"),
                Type::Slice(e) if matches!(&**e, Type::Primitive(u) if u == "u8") => Slot::carried("", given, "Held", "copied as a `Vec<u8>`: `held-bytes`"),
                Type::Slice(_) | Type::DynTrait(_) => Slot::not("", given, "a borrowed slice or trait object"),
                _ => Slot::carried("", given, "Held", "cloned (its type must be `Clone`)"),
            },
            Type::ResolvedPath(p) => match short(&p.path) {
                "Option" | "Result" => {
                    let what = if short(&p.path) == "Option" { "`None`" } else { "`Err`" };
                    let kept = if what == "`Err`" { ", the error kept for `route-error`" } else { "" };
                    match first_arg(p) {
                        Some(Type::Tuple(v)) if v.is_empty() => Slot::carried("", given, "Unit", format!("nothing; an `Err` kept for `route-error`")),
                        Some(s) if scalar(s).is_some() => Slot::carried("", given, scalar(s).unwrap_or("I64"), format!("{what} is the failure value{kept}")),
                        Some(Type::BorrowedRef { type_, .. }) if scalar(type_).is_none() && what == "`None`" => {
                            Slot::not("", given, "an `Option<&T>` of a non-scalar `T`; nearest, `Index::index` or an accessor returning an owned value")
                        }
                        _ => Slot::carried("", given, "Held", format!("the value, or an empty `Held` (`held-ok` False) for {what}{kept}")),
                    }
                }
                "String" | "PathBuf" => Slot::carried("", given, "Held", "`held-text`"),
                "Vec" if first_arg(p).is_some_and(|a| matches!(a, Type::Primitive(u) if u == "u8")) => Slot::carried("", given, "Held", "`held-bytes`"),
                _ => Slot::carried("", given, "Held", "held: pass it on to the next call, `release` it when done"),
            },
            Type::Generic(g) if g == "Self" => Slot::carried("", given, "Held", format!("a `{}`, held", self.self_name())),
            Type::Generic(_) => Slot::carried("", given, "Held", "held; its type named in the path"),
            Type::ImplTrait(_) => Slot::not("", given, "an `impl Trait` result, whose type no later call can name"),
            Type::Array { .. } => Slot::carried("", given, "Held", "held"),
            _ => Slot::not("", given, "a type no route returns yet"),
        }
    }
}

/// `AsRef<[u8]>` pins to `&[u8]`, `AsRef<str>` to `&str`, `AsRef<Path>` to `&Path`.
fn as_ref_pin(bounds: &[GenericBound]) -> Option<String> {
    for b in bounds {
        let GenericBound::TraitBound { trait_, .. } = b else { continue };
        if short(&trait_.path) != "AsRef" {
            continue;
        }
        return match first_arg(trait_)? {
            Type::Slice(e) if matches!(&**e, Type::Primitive(u) if u == "u8") => Some("&[u8]".into()),
            Type::Primitive(s) if s == "str" => Some("&str".into()),
            Type::ResolvedPath(p) if short(&p.path) == "Path" => Some("&std::path::Path".into()),
            _ => None,
        };
    }
    None
}

fn mentions(t: &Type, g: &str) -> bool {
    match t {
        Type::Generic(n) => n == g,
        Type::BorrowedRef { type_, .. } | Type::RawPointer { type_, .. } | Type::Slice(type_) | Type::Array { type_, .. } => mentions(type_, g),
        Type::Tuple(v) => v.iter().any(|t| mentions(t, g)),
        Type::ResolvedPath(p) => match p.args.as_deref() {
            Some(GenericArgs::AngleBracketed { args, .. }) => args.iter().any(|a| matches!(a, GenericArg::Type(t) if mentions(t, g))),
            _ => false,
        },
        Type::QualifiedPath { self_type, .. } => mentions(self_type, g),
        _ => false,
    }
}

fn show_self(t: &Type) -> String {
    match t {
        Type::BorrowedRef { is_mutable, type_, lifetime } if matches!(&**type_, Type::Generic(s) if s == "Self") => {
            format!("&{}{}self", lifetime.as_deref().map(|l| format!("{l} ")).unwrap_or_default(), if *is_mutable { "mut " } else { "" })
        }
        Type::Generic(s) if s == "Self" => "self".into(),
        t => format!("self: {}", show(t)),
    }
}

/// A type as Rust source writes it.
pub fn show(t: &Type) -> String {
    match t {
        Type::ResolvedPath(p) => format!("{}{}", p.path, show_args(p.args.as_deref())),
        Type::DynTrait(d) => {
            let mut parts: Vec<String> = d.traits.iter().map(|p| format!("{}{}", p.trait_.path, show_args(p.trait_.args.as_deref()))).collect();
            if let Some(l) = &d.lifetime {
                parts.push(l.clone());
            }
            format!("dyn {}", parts.join(" + "))
        }
        Type::Generic(g) | Type::Primitive(g) => g.clone(),
        Type::FunctionPointer(f) => {
            let ins: Vec<String> = f.sig.inputs.iter().map(|(_, t)| show(t)).collect();
            format!("fn({}){}", ins.join(", "), f.sig.output.as_ref().map(|o| format!(" -> {}", show(o))).unwrap_or_default())
        }
        Type::Tuple(v) => format!("({})", v.iter().map(show).collect::<Vec<_>>().join(", ")),
        Type::Slice(e) => format!("[{}]", show(e)),
        Type::Array { type_, len } => format!("[{}; {len}]", show(type_)),
        Type::Pat { type_, .. } => show(type_),
        Type::ImplTrait(b) => format!("impl {}", show_bounds(b)),
        Type::Infer => "_".into(),
        Type::RawPointer { is_mutable, type_ } => format!("*{} {}", if *is_mutable { "mut" } else { "const" }, show(type_)),
        Type::BorrowedRef { lifetime, is_mutable, type_ } => format!(
            "&{}{}{}",
            lifetime.as_deref().map(|l| format!("{l} ")).unwrap_or_default(),
            if *is_mutable { "mut " } else { "" },
            show(type_)
        ),
        Type::QualifiedPath { name, args, self_type, trait_ } => match trait_ {
            Some(tr) if !tr.path.is_empty() => format!("<{} as {}>::{name}{}", show(self_type), tr.path, show_args(args.as_deref())),
            Some(_) => format!("{}::{name}{}", show(self_type), show_args(args.as_deref())),
            None => format!("{}::{name}{}", show(self_type), show_args(args.as_deref())),
        },
    }
}

fn show_args(a: Option<&GenericArgs>) -> String {
    match a {
        Some(GenericArgs::AngleBracketed { args, constraints }) if !args.is_empty() || !constraints.is_empty() => {
            let mut parts: Vec<String> = args
                .iter()
                .map(|a| match a {
                    GenericArg::Lifetime(l) => l.clone(),
                    GenericArg::Type(t) => show(t),
                    GenericArg::Const(c) => c.expr.clone(),
                    GenericArg::Infer => "_".into(),
                })
                .collect();
            for c in constraints {
                parts.push(match &c.binding {
                    rustdoc_types::AssocItemConstraintKind::Equality(Term::Type(t)) => format!("{} = {}", c.name, show(t)),
                    rustdoc_types::AssocItemConstraintKind::Equality(Term::Constant(k)) => format!("{} = {}", c.name, k.expr),
                    rustdoc_types::AssocItemConstraintKind::Constraint(b) => format!("{}: {}", c.name, show_bounds(b)),
                });
            }
            format!("<{}>", parts.join(", "))
        }
        Some(GenericArgs::Parenthesized { inputs, output }) => format!(
            "({}){}",
            inputs.iter().map(show).collect::<Vec<_>>().join(", "),
            output.as_ref().map(|o| format!(" -> {}", show(o))).unwrap_or_default()
        ),
        _ => String::new(),
    }
}

fn show_bounds(b: &[GenericBound]) -> String {
    b.iter()
        .map(|b| match b {
            GenericBound::TraitBound { trait_, modifier, .. } => format!(
                "{}{}{}",
                match modifier {
                    rustdoc_types::TraitBoundModifier::Maybe => "?",
                    rustdoc_types::TraitBoundModifier::MaybeConst => "~const ",
                    _ => "",
                },
                trait_.path,
                show_args(trait_.args.as_deref())
            ),
            GenericBound::Outlives(l) => l.clone(),
            GenericBound::Use(_) => "use<..>".into(),
        })
        .collect::<Vec<_>>()
        .join(" + ")
}

fn show_params(g: &Generics) -> String {
    let parts: Vec<String> = g
        .params
        .iter()
        .filter_map(|p| match &p.kind {
            GenericParamDefKind::Lifetime { .. } => Some(p.name.clone()),
            GenericParamDefKind::Type { is_synthetic: true, .. } => None,
            GenericParamDefKind::Type { bounds, .. } if bounds.is_empty() => Some(p.name.clone()),
            GenericParamDefKind::Type { bounds, .. } => Some(format!("{}: {}", p.name, show_bounds(bounds))),
            GenericParamDefKind::Const { type_, .. } => Some(format!("const {}: {}", p.name, show(type_))),
        })
        .collect();
    if parts.is_empty() { String::new() } else { format!("<{}>", parts.join(", ")) }
}

fn show_where(g: &Generics) -> String {
    let parts: Vec<String> = g
        .where_predicates
        .iter()
        .filter_map(|w| match w {
            WherePredicate::BoundPredicate { type_, bounds, .. } => Some(format!("{}: {}", show(type_), show_bounds(bounds))),
            _ => None,
        })
        .collect();
    if parts.is_empty() { String::new() } else { format!("\nwhere\n    {}", parts.join(",\n    ")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prim(p: &str) -> Type {
        Type::Primitive(p.into())
    }

    fn path(name: &str, args: Vec<Type>) -> Type {
        Type::ResolvedPath(Path {
            path: name.into(),
            id: Id(0),
            args: Some(Box::new(GenericArgs::AngleBracketed { args: args.into_iter().map(GenericArg::Type).collect(), constraints: vec![] })),
        })
    }

    fn reference(t: Type) -> Type {
        Type::BorrowedRef { lifetime: None, is_mutable: false, type_: Box::new(t) }
    }

    fn ctx() -> Ctx<'static> {
        let implementors = Box::leak(Box::new(BTreeMap::new()));
        Ctx { generics: vec![], self_given: Some("semver::Version".into()), implementors }
    }

    #[test]
    fn params() {
        let c = ctx();
        assert_eq!(c.param("n", &prim("u32"), &[]).0.cinch, Some("U32"));
        assert_eq!(c.param("t", &reference(prim("str")), &[]).0.cinch, Some("Held"));
        assert_eq!(c.param("b", &reference(Type::Slice(Box::new(prim("u8")))), &[]).0.cinch, Some("Held"));
        assert_eq!(c.param("s", &reference(Type::Slice(Box::new(prim("i64")))), &[]).0.cinch, None);
        assert_eq!(c.param("o", &path("Option", vec![prim("i64")]), &[]).0.cinch, None);
        assert_eq!(c.param("o", &path("Option", vec![reference(prim("str"))]), &[]).0.cinch, Some("Held"));
        assert_eq!(c.param("s", &path("String", vec![]), &[]).0.cinch, Some("Given"));
        assert_eq!(c.param("self", &reference(Type::Generic("Self".into())), &[]).0.cinch, Some("Held"));
        assert_eq!(c.param("x", &prim("u128"), &[]).0.cinch, None);
    }

    #[test]
    fn as_ref_is_pinned() {
        let bound = GenericBound::TraitBound {
            trait_: Path {
                path: "AsRef".into(),
                id: Id(1),
                args: Some(Box::new(GenericArgs::AngleBracketed { args: vec![GenericArg::Type(Type::Slice(Box::new(prim("u8"))))], constraints: vec![] })),
            },
            generic_params: vec![],
            modifier: rustdoc_types::TraitBoundModifier::None,
        };
        let (slot, pin) = ctx().generic("input", "T".into(), &[bound]);
        assert_eq!(slot.cinch, Some("Held"));
        assert_eq!(pin.as_deref(), Some("&[u8]"));
    }

    #[test]
    fn results() {
        let c = ctx();
        assert_eq!(c.result(None).cinch, Some("Unit"));
        assert_eq!(c.result(Some(&prim("bool"))).cinch, Some("I64"));
        assert_eq!(c.result(Some(&path("Option", vec![prim("u64")]))).cinch, Some("U64"));
        assert_eq!(c.result(Some(&path("Result", vec![Type::Tuple(vec![]), path("Error", vec![])]))).cinch, Some("Unit"));
        assert_eq!(c.result(Some(&path("Result", vec![path("Version", vec![]), path("Error", vec![])]))).cinch, Some("Held"));
        assert_eq!(c.result(Some(&path("Option", vec![reference(path("Value", vec![]))]))).cinch, None);
        assert_eq!(c.result(Some(&Type::Tuple(vec![prim("u8"), prim("u8")]))).cinch, None);
        assert_eq!(c.result(Some(&reference(prim("str")))).cinch, Some("Held"));
    }
}
