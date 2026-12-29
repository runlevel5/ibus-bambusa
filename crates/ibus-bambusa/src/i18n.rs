//! Message translation for the engine, without libintl.
//!
//! The engine only needs to look up a handful of UI strings, so instead of
//! binding gettext (whose `setlocale` is process-global and not thread-safe)
//! it reads the compiled catalogue itself: pick the language from the
//! environment the way gettext does, load
//! `/usr/share/locale/<lang>/LC_MESSAGES/ibus-bambusa.mo`, and keep its
//! entries in a map. Nothing here touches the C locale.
//!
//! Only plain UTF-8 messages are supported — no plural forms and no message
//! contexts — which is all the engine uses.

use std::collections::HashMap;
use std::io::Read;
use std::sync::OnceLock;
use std::{env, fs};

const DOMAIN: &str = "ibus-bambusa";
/// Where the build installs message catalogues (Meson passes its `localedir`).
const LOCALEDIR: &str = match option_env!("BAMBUSA_LOCALEDIR") {
    Some(dir) => dir,
    None => "/usr/share/locale",
};

/// Upper bound on a catalogue we are willing to read (the real one is ~5 KiB).
const MAX_CATALOG_BYTES: u64 = 1 << 20;

type Catalog = HashMap<String, String>;

/// Translate `msgid` into the session language, or return it unchanged when
/// there is no catalogue or no translation for it.
///
/// Named `gettext` so `xgettext` keeps extracting the call sites.
pub fn gettext(msgid: &str) -> String {
    static CATALOG: OnceLock<Option<Catalog>> = OnceLock::new();
    CATALOG
        .get_or_init(load_catalog)
        .as_ref()
        .and_then(|catalog| catalog.get(msgid))
        .map_or_else(|| msgid.to_string(), Clone::clone)
}

/// Load the first catalogue that exists for the session's language list.
fn load_catalog() -> Option<Catalog> {
    languages(|key| env::var(key).ok()).iter().find_map(|lang| {
        let path = format!("{LOCALEDIR}/{lang}/LC_MESSAGES/{DOMAIN}.mo");
        let mut data = Vec::new();
        fs::File::open(path)
            .ok()?
            .take(MAX_CATALOG_BYTES)
            .read_to_end(&mut data)
            .ok()?;
        parse_mo(&data)
    })
}

/// The catalogue directory names to try, most specific first, following
/// gettext's rules: the message locale comes from `LC_ALL`, `LC_MESSAGES` or
/// `LANG`; unless that is the C locale, a colon-separated `LANGUAGE` list
/// takes priority over it.
fn languages(getenv: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let var = |key: &str| getenv(key).filter(|value| !value.is_empty());
    let Some(locale) = var("LC_ALL")
        .or_else(|| var("LC_MESSAGES"))
        .or_else(|| var("LANG"))
    else {
        return Vec::new();
    };
    if is_c_locale(&locale) {
        return Vec::new();
    }

    let mut out = Vec::new();
    for entry in var("LANGUAGE").unwrap_or(locale).split(':') {
        // "C" in the list means "stop here and leave the text untranslated".
        if is_c_locale(entry) {
            break;
        }
        for candidate in expand_locale(entry) {
            if !out.contains(&candidate) {
                out.push(candidate);
            }
        }
    }
    out
}

fn is_c_locale(locale: &str) -> bool {
    let name = locale.split(['.', '@']).next().unwrap_or(locale);
    name == "C" || name == "POSIX"
}

/// Expand `ll_CC.codeset@modifier` into the directory names gettext would
/// try: with the modifier first, then without; with the territory first, then
/// the bare language. The codeset is dropped. Anything that is not a plain
/// locale name yields nothing, so the environment cannot steer the path
/// outside the locale directory.
fn expand_locale(locale: &str) -> Vec<String> {
    let (rest, modifier) = match locale.split_once('@') {
        Some((rest, modifier)) => (rest, Some(modifier)),
        None => (locale, None),
    };
    let rest = rest.split_once('.').map_or(rest, |(name, _codeset)| name);
    let language = rest.split_once('_').map_or(rest, |(lang, _territory)| lang);

    let plain = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !plain(rest) || modifier.is_some_and(|m| !plain(m)) {
        return Vec::new();
    }

    let mut out = Vec::new();
    if let Some(modifier) = modifier {
        out.push(format!("{rest}@{modifier}"));
        if language != rest {
            out.push(format!("{language}@{modifier}"));
        }
    }
    out.push(rest.to_string());
    if language != rest {
        out.push(language.to_string());
    }
    out
}

/// A GNU `.mo` file: a header of `u32`s followed by two tables of
/// `(length, offset)` pairs, one for the original strings and one for their
/// translations. Every access is bounds-checked; a malformed file yields
/// `None` rather than a panic.
struct Mo<'a> {
    data: &'a [u8],
    read: fn([u8; 4]) -> u32,
}

impl<'a> Mo<'a> {
    fn u32_at(&self, offset: usize) -> Option<usize> {
        let bytes = self.data.get(offset..offset.checked_add(4)?)?;
        usize::try_from((self.read)(bytes.try_into().ok()?)).ok()
    }

    /// The `index`th string of the table at `table`, if it is valid UTF-8.
    fn string(&self, table: usize, index: usize) -> Option<&'a str> {
        let entry = table.checked_add(index.checked_mul(8)?)?;
        let len = self.u32_at(entry)?;
        let offset = self.u32_at(entry.checked_add(4)?)?;
        std::str::from_utf8(self.data.get(offset..offset.checked_add(len)?)?).ok()
    }
}

/// Parse a `.mo` catalogue into a `msgid -> msgstr` map.
fn parse_mo(data: &[u8]) -> Option<Catalog> {
    // The magic number 0x950412de tells us the file's byte order.
    let read = match data.get(..4)? {
        [0xde, 0x12, 0x04, 0x95] => u32::from_le_bytes,
        [0x95, 0x04, 0x12, 0xde] => u32::from_be_bytes,
        _ => return None,
    };
    let mo = Mo { data, read };

    // Major revisions 0 and 1 share this layout; refuse anything newer.
    if mo.u32_at(4)? >> 16 > 1 {
        return None;
    }
    let count = mo.u32_at(8)?;
    let originals = mo.u32_at(12)?;
    let translations = mo.u32_at(16)?;
    // Both tables have to fit in the file, which also bounds the loop below.
    if count > data.len() / 8 {
        return None;
    }

    let mut catalog = Catalog::new();
    for index in 0..count {
        let (Some(msgid), Some(msgstr)) =
            (mo.string(originals, index), mo.string(translations, index))
        else {
            continue;
        };
        // Skip the header entry (empty msgid), untranslated entries, and the
        // plural / context forms we do not support (NUL and EOT separators).
        if msgid.is_empty() || msgstr.is_empty() || msgid.contains(['\0', '\u{4}']) {
            continue;
        }
        catalog.insert(msgid.to_string(), msgstr.to_string());
    }
    Some(catalog)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a `.mo` file holding `entries`, in either byte order.
    fn build_mo(entries: &[(&str, &str)], big_endian: bool) -> Vec<u8> {
        let put = |out: &mut Vec<u8>, value: usize| {
            let value = u32::try_from(value).unwrap();
            out.extend(if big_endian {
                value.to_be_bytes()
            } else {
                value.to_le_bytes()
            });
        };
        let count = entries.len();
        let originals = 28;
        let translations = originals + count * 8;
        let mut strings = Vec::new();
        let mut tables = [Vec::new(), Vec::new()];
        let base = translations + count * 8;
        for (table, pick) in tables.iter_mut().zip([0usize, 1]) {
            for entry in entries {
                let text = if pick == 0 { entry.0 } else { entry.1 };
                put(table, text.len());
                put(table, base + strings.len());
                strings.extend(text.as_bytes());
                strings.push(0);
            }
        }

        let mut out = Vec::new();
        put(&mut out, 0x9504_12de);
        put(&mut out, 0); // revision
        put(&mut out, count);
        put(&mut out, originals);
        put(&mut out, translations);
        put(&mut out, 0); // hash table size
        put(&mut out, 0); // hash table offset
        out.extend(&tables[0]);
        out.extend(&tables[1]);
        out.extend(strings);
        out
    }

    const ENTRIES: &[(&str, &str)] = &[
        ("", "Content-Type: text/plain; charset=UTF-8\n"),
        ("Preferences", "Tùy chỉnh"),
        ("Untranslated", ""),
        ("ctx\u{4}Open", "Mở"),
        ("file\0files", "tệp\0tệp"),
    ];

    #[test]
    fn parses_both_byte_orders() {
        for big_endian in [false, true] {
            let catalog = parse_mo(&build_mo(ENTRIES, big_endian)).unwrap();
            assert_eq!(catalog.get("Preferences").unwrap(), "Tùy chỉnh");
            // Header, untranslated, context and plural entries are left out.
            assert_eq!(catalog.len(), 1);
        }
    }

    #[test]
    fn malformed_input_never_panics() {
        assert!(parse_mo(b"").is_none());
        assert!(parse_mo(b"not a catalogue at all, just text").is_none());

        let good = build_mo(ENTRIES, false);
        // Every truncation either fails cleanly or drops the cut-off entries.
        for len in 0..good.len() {
            let _ = parse_mo(&good[..len]);
        }
        // Corrupting any single header/table byte must not panic either.
        for index in 0..28 + ENTRIES.len() * 16 {
            let mut bad = good.clone();
            bad[index] = 0xff;
            let _ = parse_mo(&bad);
        }
        // A count far larger than the file is rejected outright.
        let mut huge = good.clone();
        huge[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(parse_mo(&huge).is_none());
        // A newer major revision is refused.
        let mut newer = good;
        newer[4..8].copy_from_slice(&(2u32 << 16).to_le_bytes());
        assert!(parse_mo(&newer).is_none());
    }

    #[test]
    fn invalid_utf8_translation_is_skipped() {
        let mut data = build_mo(&[("Preferences", "abcd")], false);
        let len = data.len();
        data[len - 3] = 0xff; // inside "abcd"
        assert!(parse_mo(&data).unwrap().is_empty());
    }

    fn langs(vars: &[(&str, &str)]) -> Vec<String> {
        languages(|key| {
            vars.iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| value.to_string())
        })
    }

    #[test]
    fn language_selection_follows_gettext() {
        assert_eq!(langs(&[("LANG", "vi_VN.UTF-8")]), ["vi_VN", "vi"]);
        assert_eq!(langs(&[("LANG", "vi")]), ["vi"]);
        // LC_ALL beats LC_MESSAGES beats LANG; empty values are ignored.
        assert_eq!(
            langs(&[("LANG", "fr_FR"), ("LC_MESSAGES", "vi_VN"), ("LC_ALL", "")]),
            ["vi_VN", "vi"]
        );
        assert_eq!(
            langs(&[("LANG", "fr_FR"), ("LC_ALL", "de_DE.UTF-8")]),
            ["de_DE", "de"]
        );
        // LANGUAGE is a priority list that overrides the locale...
        assert_eq!(
            langs(&[("LANG", "en_AU.UTF-8"), ("LANGUAGE", "vi:fr_CA")]),
            ["vi", "fr_CA", "fr"]
        );
        // ...but not when the locale is C, or when nothing sets a locale.
        assert!(langs(&[("LANG", "C.UTF-8"), ("LANGUAGE", "vi")]).is_empty());
        assert!(langs(&[("LC_ALL", "POSIX"), ("LANG", "vi_VN")]).is_empty());
        assert!(langs(&[("LANGUAGE", "vi")]).is_empty());
        assert!(langs(&[]).is_empty());
        // "C" inside LANGUAGE stops the search.
        assert_eq!(
            langs(&[("LANG", "en_AU.UTF-8"), ("LANGUAGE", "vi:C:fr")]),
            ["vi"]
        );
    }

    #[test]
    fn locale_expansion() {
        assert_eq!(
            expand_locale("sr_RS.UTF-8@latin"),
            ["sr_RS@latin", "sr@latin", "sr_RS", "sr"]
        );
        assert_eq!(expand_locale("vi"), ["vi"]);
        // Names that could escape the locale directory are refused.
        assert!(expand_locale("../../etc").is_empty());
        assert!(expand_locale("vi/../..").is_empty());
        assert!(expand_locale("").is_empty());
        assert!(expand_locale("vi@../x").is_empty());
    }
}
