//! Output charset encoding: convert composed Unicode text into a target
//! Vietnamese charset.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::LazyLock;

use crate::charset::CHARSETS;

const UNICODE: &str = "Unicode";

type CharMap = HashMap<char, &'static str>;

static CHARSET_MAPS: LazyLock<HashMap<&'static str, CharMap>> = LazyLock::new(|| {
    CHARSETS
        .iter()
        .map(|(name, entries)| (*name, entries.iter().copied().collect()))
        .collect()
});

/// An output charset: how composed Unicode text is written out. Look one up
/// once with [`Charset::from_name`] and reuse it.
#[derive(Clone, Copy, Debug)]
pub struct Charset {
    name: &'static str,
    /// The per-character replacements; `None` for Unicode itself.
    map: Option<&'static CharMap>,
}

impl Charset {
    /// Plain Unicode: text passes through unchanged.
    pub const UNICODE: Self = Self {
        name: UNICODE,
        map: None,
    };

    /// The charset called `name` (one of [`charset_names`]), if there is one.
    pub fn from_name(name: &str) -> Option<Self> {
        if name == UNICODE {
            return Some(Self::UNICODE);
        }
        let (name, map) = CHARSET_MAPS.get_key_value(name)?;
        Some(Self {
            name,
            map: Some(map),
        })
    }

    pub fn name(self) -> &'static str {
        self.name
    }

    /// Encode composed Unicode `input`. Characters the charset has no entry
    /// for are kept as they are.
    pub fn encode(self, input: &str) -> Cow<'_, str> {
        let Some(map) = self.map else {
            return Cow::Borrowed(input);
        };
        let mut out = String::with_capacity(input.len());
        for chr in input.chars() {
            match map.get(&chr) {
                Some(s) => out.push_str(s),
                None => out.push(chr),
            }
        }
        Cow::Owned(out)
    }
}

impl Default for Charset {
    fn default() -> Self {
        Self::UNICODE
    }
}

impl PartialEq for Charset {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}

impl Eq for Charset {}

/// Names of every supported output charset, `"Unicode"` first.
pub fn charset_names() -> Vec<&'static str> {
    let mut names = vec![UNICODE];
    names.extend(CHARSETS.iter().map(|(name, _)| *name));
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(charset: &str, input: &str) -> String {
        Charset::from_name(charset)
            .unwrap()
            .encode(input)
            .into_owned()
    }

    #[test]
    fn every_listed_name_resolves() {
        for name in charset_names() {
            assert_eq!(Charset::from_name(name).unwrap().name(), name);
        }
    }

    #[test]
    fn unicode_passes_through() {
        assert_eq!(encode("Unicode", "tiếng việt"), "tiếng việt");
        assert_eq!(Charset::default(), Charset::UNICODE);
        assert!(Charset::from_name("Totally unknown").is_none());
    }

    #[test]
    fn ncr_decimal_and_hex() {
        assert_eq!(encode("NCR Decimal", "đ"), "&#273;");
        assert_eq!(encode("NCR Hex", "đ"), "&#x111;");
        // ASCII characters are not in the table, so they pass through.
        assert_eq!(encode("NCR Decimal", "abc"), "abc");
    }

    #[test]
    fn c_string_charsets_emit_literal_escapes() {
        assert_eq!(encode("Unicode C string Hex", "đ"), r"\x111");
        assert_eq!(encode("Unicode C string Decimal", "đ"), r"\u273");
    }

    #[test]
    fn names_include_unicode_and_legacy() {
        let names = charset_names();
        assert_eq!(names[0], "Unicode");
        assert!(names.contains(&"TCVN3 (ABC)"));
        assert!(names.contains(&"VNI Windows"));
        assert_eq!(names.len(), 17); // Unicode + 16 tables
    }
}
