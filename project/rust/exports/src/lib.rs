//! `library!()`: a Cinch library's exports as Rust functions, read from the manifest
//! cinch-project writes beside the library (cinch-bindings' project/src/exports.rs says what it
//! holds), each time the crate compiles. The items exist only in the compiler; nothing is
//! written to a file a person keeps.
//!
//! Each export becomes `pub fn <name>`, named as the Cinch function with hyphens as
//! underscores, calling the C symbol. An argument of kind `bytes` (a `RawPtr U8` and the
//! integer after it, its length) takes `impl AsRef<[u8]>`, so a `&str`, `String`, `&[u8]` or
//! `Vec<u8>`; a number takes its C type. A `Bytes` result comes back as `Vec<u8>`: the function
//! copies the contents out and releases the library's value before it returns, through the
//! runtime entry points the manifest names under `runtime`. An export ending in a buffer the
//! caller lends, a `RawPtr U8` named `out` and the integer `cap` after it, returns
//! `Result<Vec<u8>, Error>`: the function lends the buffer, sized from the call's byte-string
//! arguments and lent again at the size the export asks for when it was too small, and
//! returns `Err(Error { code })` when the export returns a negative number. An export whose result is
//! `{ status: I64 | status <= 0 }` returns `Result<(), Error>`: `Ok(())` for 0. Every export whose
//! arguments are byte strings and integers and whose result is one or the other is also called
//! by name through the hidden `cases::call(name, args)`, so a fixed harness can run a library's
//! cases from data (cinch-bindings' project/cases/check.rs). `leak_check()` runs the library's
//! leak check: under `CINCH_LEAK_CHECK=1` it writes the `cinch-leak:` line to stderr, and it
//! returns false when blocks leaked. Such a function is safe to call: an export reads the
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
        "bool" => quote!(bool),
        "ptr" => quote!(*mut ::core::ffi::c_void),
        "void" => quote!(()),
        _ => return None,
    })
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

/// The library's runtime entry points for reading and releasing a `Bytes` result, as the
/// manifest names them: (len, data, drop).
struct Runtime {
    len: Ident,
    data: Ident,
    drop: Ident,
}

impl Runtime {
    fn read(doc: &Value) -> Option<Runtime> {
        let runtime = doc.get("runtime")?;
        let at = |k: &str| Some(Ident::new(runtime.get(k)?.as_str()?, Span::call_site()));
        Some(Runtime { len: at("bytes_len")?, data: at("bytes_data")?, drop: at("drop")? })
    }

    fn declarations(&self) -> Tokens {
        let Runtime { len, data, drop } = self;
        quote! {
            fn #len(word: i64) -> i64;
            fn #data(word: i64) -> i64;
            fn #drop(word: i64);
        }
    }
}

/// `leak_check()`, when the manifest names the library's leak check.
fn leak_check(doc: &Value) -> Option<(Tokens, Tokens)> {
    let symbol = Ident::new(doc.get("runtime")?.get("leak_check")?.as_str()?, Span::call_site());
    let declaration = quote!(fn #symbol(code: i64) -> i64;);
    let function = quote! {
        /// The library's leak check: under `CINCH_LEAK_CHECK=1` it writes the runtime's
        /// `cinch-leak:` line to stderr, and it returns false when blocks leaked; otherwise it
        /// does nothing and returns true. Call it once, when the program is done with the library.
        pub fn leak_check() -> bool {
            // SAFETY: the runtime's leak check reads its own counters only.
            unsafe { #symbol(0) == 0 }
        }
    };
    Some((declaration, function))
}

/// Whether an export's result says only accepted (0) or refused (negative, the code negated).
fn is_status(export: &Value) -> bool {
    export.get("status").and_then(Value::as_bool).unwrap_or(false)
}

/// The extern declaration and the safe (or unsafe) function for one export, or None when a
/// parameter or the result has no C type the routes pass.
fn bind(export: &Value, runtime: Option<&Runtime>) -> Option<(Tokens, Tokens, Option<Tokens>)> {
    let symbol = Ident::new(text(export, "symbol"), Span::call_site());
    let name = Ident::new_raw(text(export, "name"), Span::call_site());
    let params = export.get("params")?.as_array()?;
    let args = export.get("args")?.as_array()?;
    let result_c = export.get("result")?.get("c")?.as_str()?;
    let status = is_status(export);
    // A `Bytes` result crosses as the value's handle, a word; the function returns a copy.
    let (wire_result, result, finish) = if result_c == "bytes" {
        let Runtime { len, data, drop } = runtime?;
        let finish = quote! {
            // SAFETY: the handle is the export's owned `Bytes`, read before it is released once.
            unsafe {
                let out = ::core::slice::from_raw_parts(#data(word) as usize as *const u8, #len(word) as usize).to_vec();
                #drop(word);
                out
            }
        };
        (quote!(i64), quote!(::std::vec::Vec<u8>), finish)
    } else if status {
        let ty = rust_type(result_c)?;
        (ty, quote!(::core::result::Result<(), Error>), quote!(if word == 0 { Ok(()) } else { Err(Error { code: -word }) }))
    } else {
        let ty = rust_type(result_c)?;
        (ty.clone(), ty, quote!(word))
    };
    let mut c_types: Vec<Tokens> = params.iter().map(|p| rust_type(p.get("c")?.as_str()?)).collect::<Option<_>>()?;
    let (mut inputs, mut prepare, mut words, mut raw) = (vec![], vec![], vec![], false);
    let (mut lent, mut out) = (vec![], false);
    // What `cases::call` matches, converts and passes on, while every argument is one it takes.
    let (mut patterns, mut converts, mut passed, mut listed) = (vec![], vec![], vec![], true);
    for arg in args {
        let at = Ident::new_raw(text(arg, "name"), Span::call_site());
        let index: Vec<usize> = arg.get("params")?.as_array()?.iter().filter_map(|i| i.as_u64().map(|i| i as usize)).collect();
        let given = Ident::new(&format!("a{}", patterns.len()), Span::call_site());
        match text(arg, "kind") {
            "out" => {}
            "bytes" => {
                patterns.push(quote!(Arg::Bytes(#given)));
                passed.push(quote!(#given));
            }
            "ptr" | "f32" | "f64" => listed = false,
            "bool" => {
                patterns.push(quote!(Arg::Int(#given)));
                passed.push(quote!(*#given != 0));
            }
            kind => {
                let ty = rust_type(kind)?;
                let wrong = format!("{} does not hold", text(arg, "name"));
                patterns.push(quote!(Arg::Int(#given)));
                converts.push(quote!(let #given = <#ty>::try_from(*#given).map_err(|_| format!("{} {}", #wrong, #given))?;));
                passed.push(quote!(#given));
            }
        }
        match text(arg, "kind") {
            "out" => {
                let cap = c_types.get(index[1])?.clone();
                c_types[index[0]] = quote!(*mut u8);
                words.push(quote!(__out.as_mut_ptr()));
                words.push(quote!(__out.len() as #cap));
                out = true;
            }
            "bytes" => {
                let len = c_types.get(index[1])?.clone();
                c_types[index[0]] = quote!(*const u8);
                inputs.push(quote!(#at: impl ::core::convert::AsRef<[u8]>));
                prepare.push(quote!(let #at: &[u8] = #at.as_ref();));
                words.push(quote!(#at.as_ptr()));
                words.push(quote!(#at.len() as #len));
                lent.push(quote!(#at.len()));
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
    let declaration = quote!(fn #symbol(#(#wires: #c_types),*) -> #wire_result;);
    // The call and what the function makes of its word. With `out`, the export returns the
    // room its result needs when the buffer is too small, and the call is made again.
    let (result, body) = if out {
        let body = quote! {
            let mut __cap: usize = 4 * (0 #(+ #lent)*) + 256;
            loop {
                let mut __out = ::std::vec![0u8; __cap];
                let word = unsafe { #symbol(#(#words),*) };
                if word < 0 {
                    return Err(Error { code: -word });
                }
                if word as usize <= __out.len() {
                    __out.truncate(word as usize);
                    return Ok(__out);
                }
                __cap = word as usize;
            }
        };
        (quote!(::core::result::Result<::std::vec::Vec<u8>, Error>), body)
    } else {
        (result, quote! {
            let word = unsafe { #symbol(#(#words),*) };
            #finish
        })
    };
    let function = if raw {
        quote! {
            #[doc = #doc]
            ///
            /// # Safety
            /// Each pointer argument must be valid as the Cinch function reads it.
            pub unsafe fn #name(#(#inputs),*) -> #result {
                #(#prepare)*
                #body
            }
        }
    } else {
        quote! {
            #[doc = #doc]
            pub fn #name(#(#inputs),*) -> #result {
                #(#prepare)*
                // SAFETY: the export reads lent memory during the call only, and every
                // pointer it receives is a live slice's or the buffer made here.
                #body
            }
        }
    };
    let answer = match (out, result_c) {
        (true, _) => Some(quote! {
            match super::#name(#(#passed),*) {
                Ok(bytes) => Answer::Bytes(bytes),
                Err(e) => Answer::Refused(e.code),
            }
        }),
        (false, _) if status => Some(quote! {
            match super::#name(#(#passed),*) {
                Ok(()) => Answer::Accepted,
                Err(e) => Answer::Refused(e.code),
            }
        }),
        (false, "bytes") => Some(quote!(Answer::Bytes(super::#name(#(#passed),*)))),
        (false, "ptr" | "void" | "f32" | "f64") => None,
        (false, _) => Some(quote!(Answer::Int(super::#name(#(#passed),*) as i128))),
    };
    let arm = answer.filter(|_| listed && !raw).map(|answer| {
        let key = text(export, "name");
        quote! {
            (#key, [#(#patterns),*]) => {
                #(#converts)*
                Ok(#answer)
            }
        }
    });
    Some((declaration, function, arm))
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
    let runtime = Runtime::read(&doc);
    let (mut declarations, mut functions, mut arms) = (vec![], vec![], vec![]);
    let refuses = doc.get("exports").and_then(Value::as_array).into_iter().flatten().any(|e| {
        is_status(e) || e.get("args").and_then(Value::as_array).into_iter().flatten().any(|a| text(a, "kind") == "out")
    });
    if refuses {
        functions.push(quote! {
            /// An export refused its arguments: `code` is the number it returned, negated,
            /// which the library's documentation explains.
            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            pub struct Error {
                pub code: i64,
            }

            impl ::core::fmt::Display for Error {
                fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                    write!(f, "refused, code {}", self.code)
                }
            }

            impl ::std::error::Error for Error {}
        });
    }
    declarations.extend(runtime.as_ref().map(Runtime::declarations));
    if let Some((declaration, function)) = leak_check(&doc) {
        declarations.push(declaration);
        functions.push(function);
    }
    for export in doc.get("exports").and_then(Value::as_array).into_iter().flatten() {
        if let Some((declaration, function, arm)) = bind(export, runtime.as_ref()) {
            declarations.push(declaration);
            functions.push(function);
            arms.extend(arm);
        }
    }
    functions.push(quote! {
        /// Calls an export by name, for a harness that runs a library's cases from data.
        #[doc(hidden)]
        pub mod cases {
            /// An argument, in the order a caller of the export's function gives them.
            pub enum Arg<'a> {
                Bytes(&'a [u8]),
                Int(i128),
            }

            pub enum Answer {
                Bytes(::std::vec::Vec<u8>),
                Int(i128),
                Accepted,
                Refused(i64),
            }

            pub fn call(name: &str, args: &[Arg]) -> ::core::result::Result<Answer, ::std::string::String> {
                match (name, args) {
                    #(#arms)*
                    _ => Err(format!("no export {name:?} takes these {} arguments from a case", args.len())),
                }
            }
        }
    });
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
