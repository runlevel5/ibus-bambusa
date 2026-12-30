//! Session configuration: a plain value the frontend fills in from wherever it
//! keeps settings (GSettings, a config file, …).

use bambusa_core::EngineFlags;

use crate::flags::{InputMode, SessionFlags};

/// Runtime configuration for a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Selected input method name (e.g. `"Telex"`).
    pub input_method: String,
    /// Output charset name (e.g. `"Unicode"`).
    pub output_charset: String,
    /// Core composition flags (tone marking / auto-correct).
    pub engine_flags: EngineFlags,
    /// Session feature flags.
    pub flags: SessionFlags,
    /// The single global input mode.
    pub input_mode: InputMode,
    /// Text macros as `(shortcut, expansion)` pairs.
    pub macros: Vec<(String, String)>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            input_method: "Telex".to_string(),
            output_charset: "Unicode".to_string(),
            engine_flags: EngineFlags::STD,
            flags: SessionFlags::STD,
            input_mode: InputMode::Preedit,
            macros: Vec::new(),
        }
    }
}
