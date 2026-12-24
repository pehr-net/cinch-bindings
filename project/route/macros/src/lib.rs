//! cinch-route-macros: `imports!()`, which a bridge's root (`bridge.rs`) calls once.
//!
//! cinch-project reads a program's route imports from its foreign import declarations and
//! hands them to the bridge's build in `CINCH_ROUTE_IMPORTS`, one per line, tab-separated:
//!
//! ```text
//! rust    memchr::memmem::find      Held,Held   I64
//! python  py:pyarrow.compute.sum    Held        Held
//! ```
//!
//! the route, the symbol as declared, the declared parameter types and the result type. Each
//! line becomes one invocation of cinch-route's `rust_import!` (the symbol, the Rust path it
//! names, the types) or `python_import!` (the symbol, the dotted name after `py:`, each
//! parameter's role, the types). The tokens are built here from those fields; everything the
//! import does is in cinch-route's fixed macros and traits.
//!
//! The symbol is read as `TARGET`, `TARGET(LIST)`, either followed by `~tag`, which is
//! dropped. A Rust TARGET of `=PATH` names a value rather than a function: a constant or a
//! unit enum variant (`=u64::MAX`, `=std::cmp::Ordering::Less`), read with no parameters and
//! converted as a call's result. For Python, LIST binds the trailing parameters in order: `name=` to a keyword,
//! `*` to a sequence spread as positional arguments, `**` to a mapping spread as keywords.
//! For Rust, LIST gives one Rust type per parameter, `_` where the function's own parameter
//! type decides. A symbol that does not read this way is a `compile_error!` naming it.
//!
//! This macro is the one exception to "configure; never generate code" the crates and pypi
//! routes hold (cinch-bindings' docs/cross-language.md, "The macro"): it expands only the
//! program's own import declarations, inside the compiler, and nothing is written out. The
//! fallback within the rule differs by route. For pypi it is complete: one fixed bridge
//! function, `py_call(dotted name, args, kwargs)`, resolves the name with getattr when it runs
//! and converts by the declared shape, and the Cinch program declares that one import instead
//! of one per Python function, its keywords in a dict built with route/py's `kwargs`. For crates there is no full fallback, since Rust names a function
//! only in compiled tokens and has no reflection: the bridge can offer only a fixed registry of
//! functions compiled into it, so a crate function outside the registry needs a hand-written
//! shim again, which is what this route replaces.

use proc_macro::{Delimiter, Group, Ident, Literal, Punct, Spacing, Span, TokenStream, TokenTree};

#[proc_macro]
pub fn imports(input: TokenStream) -> TokenStream {
    if !input.is_empty() {
        return error("imports!() takes no arguments: the imports come from CINCH_ROUTE_IMPORTS");
    }
    let table = std::env::var("CINCH_ROUTE_IMPORTS").unwrap_or_default();
    let mut out = TokenStream::new();
    for line in table.lines().filter(|l| !l.trim().is_empty()) {
        out.extend(match import(line) {
            Ok(tokens) => tokens,
            Err(e) => error(&e),
        });
    }
    out
}

fn import(line: &str) -> Result<TokenStream, String> {
    let fields: Vec<&str> = line.split('\t').collect();
    let [route, symbol, params, result] = fields[..] else {
        return Err(format!("CINCH_ROUTE_IMPORTS: a line is not four tab-separated fields: {line:?}"));
    };
    let types: Vec<&str> = params.split(',').filter(|t| !t.is_empty()).collect();
    let (target, list) = split_symbol(symbol)?;
    let wrong = |what: String| format!("the route import {symbol:?}: {what}");
    // ::cinch_route::NAME!("symbol", TARGET, [ROLES,] (a0: T0 [as R0], ...) -> R);
    let mut body = TokenStream::new();
    body.extend([TokenTree::Literal(Literal::string(symbol)), punct(',')]);
    let mut signature = TokenStream::new();
    let name = match route {
        "rust" if target.starts_with('=') => {
            let value = &target[1..];
            if !types.is_empty() || list.is_some() {
                return Err(wrong("a value takes no parameters".into()));
            }
            let path: TokenStream = value.parse().map_err(|_| wrong(format!("{value:?} is not a Rust path")))?;
            let mut closure = TokenStream::new();
            closure.extend([joint('|'), punct('|')]);
            closure.extend(path);
            body.extend([TokenTree::Group(Group::new(Delimiter::Parenthesis, closure))]);
            "rust_import"
        }
        "rust" => {
            let path: TokenStream = target.parse().map_err(|_| wrong(format!("{target:?} is not a Rust path")))?;
            let hints: Vec<TokenStream> = match list {
                None => types.iter().map(|_| TokenStream::from(ident("_"))).collect(),
                Some(list) => {
                    let items = split_top(list);
                    if items.len() != types.len() {
                        return Err(wrong(format!(
                            "names {} Rust parameter types and declares {} parameters; give one type per parameter, `_` to infer it",
                            items.len(),
                            types.len()
                        )));
                    }
                    items
                        .iter()
                        .map(|t| t.parse::<TokenStream>().map_err(|_| wrong(format!("{t:?} is not a Rust type"))))
                        .collect::<Result<_, _>>()?
                }
            };
            body.extend(path);
            for (i, (t, hint)) in types.iter().zip(hints).enumerate() {
                if i > 0 {
                    signature.extend([punct(',')]);
                }
                signature.extend([ident(&format!("a{i}")), punct(':'), ident(t), ident("as")]);
                signature.extend(hint);
            }
            "rust_import"
        }
        "python" => {
            let dotted = target.strip_prefix("py:").ok_or_else(|| wrong("does not start py:".into()))?;
            let roles = python_roles(list, types.len(), dotted.starts_with('.')).map_err(wrong)?;
            body.extend([TokenTree::Literal(Literal::string(dotted)), punct(',')]);
            let mut list = TokenStream::new();
            for (i, role) in roles.iter().enumerate() {
                if i > 0 {
                    list.extend([punct(',')]);
                }
                list.extend([TokenTree::Literal(Literal::string(role))]);
            }
            body.extend([TokenTree::Group(Group::new(Delimiter::Bracket, list))]);
            for (i, t) in types.iter().enumerate() {
                if i > 0 {
                    signature.extend([punct(',')]);
                }
                signature.extend([ident(&format!("a{i}")), punct(':'), ident(t)]);
            }
            "python_import"
        }
        other => return Err(format!("CINCH_ROUTE_IMPORTS: no route {other:?}")),
    };
    body.extend([punct(','), TokenTree::Group(Group::new(Delimiter::Parenthesis, signature))]);
    body.extend([joint('-'), punct('>'), ident(result)]);
    let mut call = TokenStream::new();
    call.extend([joint(':'), punct(':'), ident("cinch_route"), joint(':'), punct(':'), ident(name), punct('!')]);
    call.extend([TokenTree::Group(Group::new(Delimiter::Parenthesis, body)), punct(';')]);
    Ok(call)
}

/// A symbol's target and its parenthesised list, if any, without its `~tag`. The list opens
/// at the first `(` outside angle brackets: a Rust path's generic arguments may hold one.
fn split_symbol(symbol: &str) -> Result<(&str, Option<&str>), String> {
    let bare = symbol.split_once('~').map_or(symbol, |(b, _)| b).trim_end();
    let mut angle = 0i32;
    let chars: Vec<(usize, char)> = bare.char_indices().collect();
    for (k, &(i, c)) in chars.iter().enumerate() {
        match c {
            '<' => angle += 1,
            '>' if k > 0 && chars[k - 1].1 == '-' => {}
            '>' => angle -= 1,
            '(' if angle == 0 => {
                let Some(list) = bare[i + 1..].strip_suffix(')') else {
                    return Err(format!("the route import {symbol:?}: its list does not end with `)`"));
                };
                return Ok((bare[..i].trim_end(), Some(list)));
            }
            _ => {}
        }
    }
    Ok((bare, None))
}

/// The items of a list split at its top-level commas, trimmed; none for an empty list.
fn split_top(list: &str) -> Vec<String> {
    let (mut items, mut depth, mut cur) = (vec![], 0i32, String::new());
    let mut prev = ' ';
    for c in list.chars() {
        match c {
            '<' | '(' | '[' => depth += 1,
            '>' if prev == '-' => {}
            '>' | ')' | ']' => depth -= 1,
            ',' if depth == 0 => {
                items.push(std::mem::take(&mut cur).trim().to_owned());
                prev = c;
                continue;
            }
            _ => {}
        }
        cur.push(c);
        prev = c;
    }
    if !cur.trim().is_empty() || !items.is_empty() {
        items.push(cur.trim().to_owned());
    }
    items
}

/// Each parameter's role in a Python call: "" positional, a keyword's name, "*" or "**".
fn python_roles(list: Option<&str>, params: usize, method: bool) -> Result<Vec<String>, String> {
    let items = list.map(split_top).unwrap_or_default();
    let mut bound: Vec<String> = vec![];
    for item in &items {
        let role = match item.as_str() {
            "*" | "**" => item.clone(),
            _ => match item.strip_suffix('=') {
                Some(name) if is_identifier(name) => name.to_owned(),
                _ => {
                    return Err(format!(
                        "{item:?} in its list is not `name=`, `*` or `**`; the list binds the trailing parameters to keywords, \
                         a spread sequence or a spread mapping"
                    ));
                }
            },
        };
        if bound.contains(&role) {
            return Err(format!("its list names {item:?} twice"));
        }
        bound.push(role);
    }
    if bound.iter().position(|r| r == "**").is_some_and(|i| i + 1 != bound.len()) {
        return Err("`**` is not last in its list; a mapping of keywords comes after every other argument".into());
    }
    let first = usize::from(method);
    if bound.len() + first > params {
        return Err(format!(
            "its list binds {} parameters and declares {params}{}",
            bound.len(),
            if method { ", one of which is the object whose method is called" } else { "" }
        ));
    }
    let mut roles = vec![String::new(); params - bound.len()];
    roles.extend(bound);
    Ok(roles)
}

/// A Python identifier as a keyword may name it (ASCII letters, digits and `_`, no leading
/// digit, not a keyword of the language): the names Python's own call syntax accepts here.
fn is_identifier(name: &str) -> bool {
    const RESERVED: &[&str] = &[
        "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif",
        "else", "except", "finally", "for", "from", "global", "if", "import", "in", "is", "lambda", "nonlocal", "not", "or",
        "pass", "raise", "return", "try", "while", "with", "yield",
    ];
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c == '_' || c.is_ascii_alphabetic())
        && chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
        && !RESERVED.contains(&name)
}

fn ident(s: &str) -> TokenTree {
    TokenTree::Ident(Ident::new(s, Span::call_site()))
}

fn punct(c: char) -> TokenTree {
    TokenTree::Punct(Punct::new(c, Spacing::Alone))
}

fn joint(c: char) -> TokenTree {
    TokenTree::Punct(Punct::new(c, Spacing::Joint))
}

/// `compile_error!("message");`
fn error(message: &str) -> TokenStream {
    let mut t = TokenStream::new();
    t.extend([ident("compile_error"), punct('!')]);
    t.extend([
        TokenTree::Group(Group::new(Delimiter::Parenthesis, TokenStream::from(TokenTree::Literal(Literal::string(message))))),
        punct(';'),
    ]);
    t
}
