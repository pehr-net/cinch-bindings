//! `library!()`: a Cinch library's exports as Rust functions, read from the manifest
//! cinch-project writes beside the library (cinch-bindings' project/src/exports.rs says what it
//! holds), each time the crate compiles. The items exist only in the compiler; nothing is
//! written to a file a person keeps.
//!
//! Each export becomes `pub fn <name>`, named as the Cinch function with hyphens as
//! underscores, calling the C symbol. An argument of kind `bytes` (a `RawPtr U8` and the
//! integer after it, its length) takes `impl AsRef<[u8]>`, so a `&str`, `String`, `&[u8]` or
//! `Vec<u8>`; a number takes its C type. Such a function is safe to call: an export reads the
//! memory a call lends during the call only, runs on the caller's thread and cannot unwind
//! (cinch-bindings' project/README.md, "Library mode", the rule a caller keeps). An export with a
//! bare pointer argument is an `unsafe fn`, the caller vouching for the pointer; one whose
//! types no route passes yet is left out, and the manifest names it.
//!
//! This macro is the one exception to "configure; never generate code" the rust route holds
//! (cinch-bindings' docs/cross-language.md, "The macro"): it expands only the library's own export
//! declarations, inside the compiler, and nothing is written out. The fallback within the rule,
//! should the exception be withdrawn or a build refuse proc macros, is one fixed function in
//! the crate root, `call(name, args: &[Arg]) -> Result<Value, CallError>`, that finds the export
//! in the manifest at run time, checks the argument count and kinds against it, and calls the
//! symbol through a fixed set of C signatures (bytes to i64, i64s to i64 and the like), with an
//! export of any other shape refused by name. What it gives up: a misspelt name or a wrong
//! argument is a run-time error rather than a compile error, an editor offers no completion or
//! signature, and every call wraps and unwraps `Arg` and `Value`.
use proc_macro::TokenStream;
use proc_macro2::{Ident, Span, TokenStream as Tokens};
use quote::quote;
use serde_json::Value;

fn error(message: String) -> TokenStream {
    quote!(compile_error!(#message);).into()
}

/// The Rust type of a C type in the manifest.
fn rust_type(c: &str) -> Option<Tokens> {
    Some(match c {
        "i8" => quote!(i8),
        "i16" => quote!(i16),
        "i32" => quote!(i32),
        "i64" => quote!(i64),
        "u8" => quote!(u8),
        "u16" => quote!(u16),
        "u32" => quote!(u32),
        "u64" => quote!(u64),
        "f32" => quote!(f32),
        "f64" => quote!(f64),
        "ptr" => quote!(*mut ::core::ffi::c_void),
        "void" => quote!(()),
        _ => return None,
    })
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

/// The extern declaration and the safe (or unsafe) function for one export, or None when a
/// parameter or the result has no C type the routes pass.
fn bind(export: &Value) -> Option<(Tokens, Tokens)> {
    let symbol = Ident::new(text(export, "symbol"), Span::call_site());
    let name = Ident::new_raw(text(export, "name"), Span::call_site());
    let params = export.get("params")?.as_array()?;
    let args = export.get("args")?.as_array()?;
    let result = rust_type(export.get("result")?.get("c")?.as_str()?)?;
    let mut c_types: Vec<Tokens> = params.iter().map(|p| rust_type(p.get("c")?.as_str()?)).collect::<Option<_>>()?;
    let (mut inputs, mut prepare, mut words, mut raw) = (vec![], vec![], vec![], false);
    for arg in args {
        let at = Ident::new_raw(text(arg, "name"), Span::call_site());
        let index: Vec<usize> = arg.get("params")?.as_array()?.iter().filter_map(|i| i.as_u64().map(|i| i as usize)).collect();
        match text(arg, "kind") {
            "bytes" => {
                let len = c_types.get(index[1])?.clone();
                c_types[index[0]] = quote!(*const u8);
                inputs.push(quote!(#at: impl ::core::convert::AsRef<[u8]>));
                prepare.push(quote!(let #at: &[u8] = #at.as_ref();));
                words.push(quote!(#at.as_ptr()));
                words.push(quote!(#at.len() as #len));
            }
            kind => {
                let ty = rust_type(kind)?;
                raw |= kind == "ptr";
                inputs.push(quote!(#at: #ty));
                words.push(quote!(#at));
            }
        }
    }
    let wires: Vec<Ident> = (0..c_types.len()).map(|i| Ident::new(&format!("p{i}"), Span::call_site())).collect();
    let doc = format!(" Cinch `{}: {}`, C symbol `{}`.", text(export, "cinch"), text(export, "type"), text(export, "symbol"));
    let declaration = quote!(fn #symbol(#(#wires: #c_types),*) -> #result;);
    let function = if raw {
        quote! {
            #[doc = #doc]
            ///
            /// # Safety
            /// Each pointer argument must be valid as the Cinch function reads it.
            pub unsafe fn #name(#(#inputs),*) -> #result {
                #(#prepare)*
                unsafe { #symbol(#(#words),*) }
            }
        }
    } else {
        quote! {
            #[doc = #doc]
            pub fn #name(#(#inputs),*) -> #result {
                #(#prepare)*
                // SAFETY: the export reads lent memory during the call only, and every
                // pointer it receives is a live slice's.
                unsafe { #symbol(#(#words),*) }
            }
        }
    };
    Some((declaration, function))
}

#[proc_macro]
pub fn library(_input: TokenStream) -> TokenStream {
    let Ok(path) = std::env::var("CINCH_EXPORTS") else {
        return error("CINCH_EXPORTS is not set: the crate's build script (project/rust/build.rs) sets it".into());
    };
    let doc: Value = match std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string())) {
        Ok(doc) => doc,
        Err(e) => return error(format!("{path}: {e}")),
    };
    if doc.get("schema").and_then(Value::as_i64) != Some(1) {
        return error(format!("{path}: not a schema 1 exports manifest"));
    }
    let (mut declarations, mut functions) = (vec![], vec![]);
    for export in doc.get("exports").and_then(Value::as_array).into_iter().flatten() {
        if let Some((declaration, function)) = bind(export) {
            declarations.push(declaration);
            functions.push(function);
        }
    }
    quote! {
        // The manifest, so the crate recompiles when it changes.
        const _: &str = include_str!(#path);
        unsafe extern "C" {
            #(#declarations)*
        }
        #(#functions)*
    }
    .into()
}
