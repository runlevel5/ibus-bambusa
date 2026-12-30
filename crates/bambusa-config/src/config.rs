//! Engine configuration, backed by GSettings (dconf).
//!
//! The engine reads it (on focus); the preferences GUI writes it. Both go
//! through the same schema, so a change in the GUI is picked up on the next
//! focus. The input method is *not* stored here — it is fixed by the IBus
//! engine name.

use bambusa_core::EngineFlags;
use gio::prelude::*;

use bambusa_session::{Config, InputMode, SessionFlags};

/// The GSettings schema id (and dconf path `/org/freedesktop/ibus/bambusa/`).
pub const SCHEMA_ID: &str = "org.freedesktop.IBus.bambusa";

/// GSettings key names, shared by the engine and the preferences GUI.
pub mod keys {
    pub const OUTPUT_CHARSET: &str = "output-charset";
    pub const INPUT_MODE: &str = "input-mode";
    pub const FREE_TONE_MARKING: &str = "free-tone-marking";
    pub const MODERN_TONE_STYLE: &str = "modern-tone-style";
    pub const SPELL_CHECK: &str = "spell-check";
    pub const SPELL_CHECK_RULES: &str = "spell-check-rules";
    pub const SPELL_CHECK_DICTS: &str = "spell-check-dicts";
    pub const AUTO_RESTORE_NON_VN: &str = "auto-restore-non-vn";
    pub const DD_FREE_STYLE: &str = "dd-free-style";
    pub const HIDE_UNDERLINE: &str = "hide-underline";
    pub const MACROS_ENABLED: &str = "macros-enabled";
    pub const AUTO_CAPITALIZE_MACROS: &str = "auto-capitalize-macros";
    pub const MACROS: &str = "macros";
    pub const WORKAROUND_FB_MESSENGER: &str = "workaround-fb-messenger";
}

/// Load settings from GSettings, falling back to defaults if the schema is
/// not installed. The input method keeps its default.
pub fn load() -> Config {
    let Some(settings) = open_settings() else {
        return Config::default();
    };
    let mut engine_flags = EngineFlags::empty();
    engine_flags.set(
        EngineFlags::FREE_TONE_MARKING,
        settings.boolean(keys::FREE_TONE_MARKING),
    );
    // STD_TONE_STYLE is the *old* first-vowel placement (hòa); the
    // "modern tone placement" key is its inverse (hoà on the second vowel).
    engine_flags.set(
        EngineFlags::STD_TONE_STYLE,
        !settings.boolean(keys::MODERN_TONE_STYLE),
    );

    let mut flags = SessionFlags::empty();
    for (key, flag) in [
        (keys::SPELL_CHECK, SessionFlags::SPELL_CHECK_ENABLED),
        (
            keys::SPELL_CHECK_RULES,
            SessionFlags::SPELL_CHECK_WITH_RULES,
        ),
        (
            keys::SPELL_CHECK_DICTS,
            SessionFlags::SPELL_CHECK_WITH_DICTS,
        ),
        (keys::AUTO_RESTORE_NON_VN, SessionFlags::AUTO_NON_VN_RESTORE),
        (keys::DD_FREE_STYLE, SessionFlags::DD_FREE_STYLE),
        (keys::HIDE_UNDERLINE, SessionFlags::NO_UNDERLINE),
        (keys::MACROS_ENABLED, SessionFlags::MACRO_ENABLED),
        (
            keys::AUTO_CAPITALIZE_MACROS,
            SessionFlags::AUTO_CAPITALIZE_MACRO,
        ),
        (
            keys::WORKAROUND_FB_MESSENGER,
            SessionFlags::WORKAROUND_FB_MESSENGER,
        ),
    ] {
        flags.set(flag, settings.boolean(key));
    }

    Config {
        output_charset: settings.string(keys::OUTPUT_CHARSET).to_string(),
        engine_flags,
        flags,
        input_mode: InputMode::from_stored(settings.enum_(keys::INPUT_MODE)),
        macros: read_macros(&settings),
        ..Config::default()
    }
}

/// Parse one stored macro, `shortcut:expansion`. Both parts are trimmed and
/// must be non-empty; the shortcut ends at the first colon.
pub fn parse_macro(entry: &str) -> Option<(String, String)> {
    let (shortcut, expansion) = entry.split_once(':')?;
    let (shortcut, expansion) = (shortcut.trim(), expansion.trim());
    (!shortcut.is_empty() && !expansion.is_empty())
        .then(|| (shortcut.to_string(), expansion.to_string()))
}

/// One macro in the form [`parse_macro`] reads.
pub fn format_macro(shortcut: &str, expansion: &str) -> String {
    format!("{shortcut}:{expansion}")
}

/// The stored macros as `(shortcut, expansion)` pairs, skipping malformed
/// entries.
pub fn read_macros(settings: &gio::Settings) -> Vec<(String, String)> {
    settings
        .strv(keys::MACROS)
        .iter()
        .filter_map(|entry| parse_macro(entry.as_str()))
        .collect()
}

/// Store `macros`, replacing what was there.
pub fn write_macros(
    settings: &gio::Settings,
    macros: &[(String, String)],
) -> Result<(), gio::glib::BoolError> {
    let entries: Vec<String> = macros.iter().map(|(k, v)| format_macro(k, v)).collect();
    settings.set_strv(keys::MACROS, entries)
}

/// Open the GSettings for our schema, or `None` if it is not installed (so the
/// engine runs on defaults instead of aborting).
fn open_settings() -> Option<gio::Settings> {
    let source = gio::SettingsSchemaSource::default()?;
    source.lookup(SCHEMA_ID, true)?;
    Some(gio::Settings::new(SCHEMA_ID))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macros_round_trip_through_their_stored_form() {
        assert_eq!(
            parse_macro(&format_macro("vn", "Việt Nam")),
            Some(("vn".to_string(), "Việt Nam".to_string()))
        );
        // The shortcut ends at the first colon; the expansion keeps the rest.
        assert_eq!(
            parse_macro(" url : https://example.org "),
            Some(("url".to_string(), "https://example.org".to_string()))
        );
    }

    #[test]
    fn incomplete_macros_are_rejected() {
        for entry in ["no colon", ":value", "key:", " : "] {
            assert_eq!(parse_macro(entry), None, "{entry:?}");
        }
    }
}
