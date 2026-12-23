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
//! names, the types) or `python_import!` (the symbol, the dotted name after `py:`, the
//! types). The tokens are built here from those fields; everything the import does is in
//! cinch-route's fixed macros and traits.
//!
//! This macro is the one exception to "configure; never generate code" the crates and pypi
//! routes hold (cinch-arrow's docs/cross-language.md, "The macro"): it expands only the
//! program's own import declarations, inside the compiler, and nothing is written out. The
//! fallback within the rule differs by route. For pypi it is complete: one fixed bridge
//! function, `py_call(dotted name, args)`, resolves the name with getattr when it runs and
//! converts by the declared shape, and the Cinch program declares that one import instead of
//! one per Python function. For crates there is no full fallback, since Rust names a function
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
    let (name, target) = match route {
        "rust" => {
            let path: TokenStream = symbol
                .parse()
                .map_err(|_| format!("the import {symbol:?} does not name a Rust path"))?;
            ("rust_import", path)
        }
        "python" => {
            let dotted = symbol.strip_prefix("py:").ok_or_else(|| format!("the import {symbol:?} does not start py:"))?;
            ("python_import", TokenStream::from(TokenTree::Literal(Literal::string(dotted))))
        }
        other => return Err(format!("CINCH_ROUTE_IMPORTS: no route {other:?}")),
    };
    // ::cinch_route::NAME!("symbol", TARGET, (a0: T0, a1: T1) -> R);
    let mut signature = TokenStream::new();
    for (i, t) in types.iter().enumerate() {
        if i > 0 {
            signature.extend([punct(',')]);
        }
        signature.extend([ident(&format!("a{i}")), punct(':'), ident(t)]);
    }
    let mut body = TokenStream::new();
    body.extend([TokenTree::Literal(Literal::string(symbol)), punct(',')]);
    body.extend(target);
    body.extend([punct(','), TokenTree::Group(Group::new(Delimiter::Parenthesis, signature))]);
    body.extend([joint('-'), punct('>'), ident(result)]);
    let mut call = TokenStream::new();
    call.extend([joint(':'), punct(':'), ident("cinch_route"), joint(':'), punct(':'), ident(name), punct('!')]);
    call.extend([TokenTree::Group(Group::new(Delimiter::Parenthesis, body)), punct(';')]);
    Ok(call)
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
