//! A package's API as a Cinch programmer calls it: what both registries' readers make, and
//! what the page and the JSON beside it are written from.
use serde::Serialize;

/// One package, as read from its own description (a Python import, rustdoc's JSON).
#[derive(Serialize)]
pub struct Description {
    /// `pypi` or `crates`: the registry, and the route that calls it.
    pub registry: &'static str,
    pub name: String,
    pub version: String,
    /// Where the description came from, in a few words ("docs.rs rustdoc JSON, format 61").
    pub source: String,
    /// The package's own documentation, as its authors wrote it.
    pub doc: Option<String>,
    pub sections: Vec<Section>,
}

/// Items of one kind or one type: "Functions", "struct Version".
#[derive(Serialize)]
pub struct Section {
    pub title: String,
    /// The type's or trait's own documentation, for a section that is one.
    pub doc: Option<String>,
    pub items: Vec<Item>,
    /// Names only: what a section lists without a declaration (derived traits, submodules).
    pub notes: Vec<String>,
}

#[derive(Serialize)]
pub struct Item {
    /// As the package's language writes it: `pub fn parse(text: &str) -> Result<Version, Error>`.
    pub signature: String,
    pub doc: Option<String>,
    /// The Cinch declaration, or none when the item is not a call (a constant, a macro).
    pub decl: Option<Decl>,
    /// Why no declaration, or what the declaration needs beyond its types.
    pub notes: Vec<String>,
}

/// `foreign import ccall "SYMBOL" NAME: P -> P -> [IO] R`, slot by slot.
#[derive(Serialize)]
pub struct Decl {
    pub symbol: String,
    pub name: String,
    pub params: Vec<Slot>,
    pub result: Slot,
}

/// One parameter or the result: the package's type, and the Cinch type that carries it.
#[derive(Serialize)]
pub struct Slot {
    /// The parameter's name, empty for the result.
    pub name: String,
    /// The package's type, as written (`&str`, `int | None`).
    pub given: String,
    /// The declared Cinch type, or none when no route carries this type yet.
    pub cinch: Option<&'static str>,
    /// How a program builds the value (a parameter) or reads it (a result), or, when not
    /// carried, why and the nearest way (docs/route-types.md).
    pub how: String,
}

impl Slot {
    pub fn carried(name: &str, given: String, cinch: &'static str, how: impl Into<String>) -> Slot {
        Slot { name: name.into(), given, cinch: Some(cinch), how: how.into() }
    }

    pub fn not(name: &str, given: String, why: impl Into<String>) -> Slot {
        Slot { name: name.into(), given, cinch: None, how: why.into() }
    }
}

impl Decl {
    /// Every parameter and the result is a type the routes carry.
    pub fn carried(&self) -> bool {
        self.result.cinch.is_some() && self.params.iter().all(|p| p.cinch.is_some())
    }

    /// The declaration as a program writes it, an uncarried type marked `<not carried: T>`.
    pub fn line(&self) -> String {
        let slot = |s: &Slot| match s.cinch {
            Some(t) => t.to_owned(),
            None => format!("<not carried: {}>", s.given),
        };
        let mut words: Vec<String> = self.params.iter().map(slot).collect();
        words.push(format!("[IO] {}", slot(&self.result)));
        format!("foreign import ccall \"{}\" {}: {}", self.symbol, self.name, words.join(" -> "))
    }
}

/// A Cinch name from a package's: `Version::bump_major` gives `version-bump-major`.
pub fn cinch_name(parts: &[&str]) -> String {
    let mut words: Vec<String> = vec![];
    for part in parts {
        let mut word = String::new();
        let mut prev_lower = false;
        for c in part.chars() {
            if c == '_' || c == '-' || c == '.' {
                words.push(std::mem::take(&mut word));
                prev_lower = false;
                continue;
            }
            if c.is_uppercase() && prev_lower {
                words.push(std::mem::take(&mut word));
            }
            prev_lower = c.is_lowercase() || c.is_ascii_digit();
            word.extend(c.to_lowercase());
        }
        words.push(word);
    }
    words.retain(|w| !w.is_empty());
    words.join("-")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(cinch_name(&["Version", "bump_major"]), "version-bump-major");
        assert_eq!(cinch_name(&["GeneralPurpose", "encode"]), "general-purpose-encode");
        assert_eq!(cinch_name(&["dumps"]), "dumps");
        assert_eq!(cinch_name(&["JSONDecoder", "raw_decode"]), "jsondecoder-raw-decode");
        assert_eq!(cinch_name(&["", "parse"]), "parse");
    }

    #[test]
    fn marked_line() {
        let d = Decl {
            symbol: "f".into(),
            name: "f".into(),
            params: vec![Slot::carried("a", "i64".into(), "I64", ""), Slot::not("b", "&[i64]".into(), "slice")],
            result: Slot::carried("", "()".into(), "Unit", ""),
        };
        assert!(!d.carried());
        assert_eq!(d.line(), "foreign import ccall \"f\" f: I64 -> <not carried: &[i64]> -> [IO] Unit");
    }
}
