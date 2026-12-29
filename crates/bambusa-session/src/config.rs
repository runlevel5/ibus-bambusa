//! Session configuration: a plain value the frontend fills in from wherever it
//! keeps settings (GSettings, a config file, …).

use bambusa_core::EngineFlags;

use crate::flags::{IBFlags, InputMode};

/// Runtime configuration for a session.
#[derive(Debug, Clone)]
pub struct Config {
    /// Selected input method name (e.g. `"Telex"`).
    pub input_method: String,
    /// Output charset name (e.g. `"Unicode"`).
    pub output_charset: String,
    /// Core composition flags (tone marking / auto-correct).
    pub engine_flags: EngineFlags,
    /// Session feature flags.
    pub ib_flags: IBFlags,
    /// The single global input mode.
    pub input_mode: InputMode,
    /// Text macros as `(shortcut, expansion)` pairs.
    pub macros: Vec<(String, String)>,
    /// Keyboard shortcut slots: five `(state, keyval)` pairs.
    pub shortcuts: [u32; 10],
}

impl Default for Config {
    fn default() -> Self {
        Self {
            input_method: "Telex".to_string(),
            output_charset: "Unicode".to_string(),
            engine_flags: EngineFlags::STD,
            ib_flags: IBFlags::STD,
            input_mode: InputMode::Preedit,
            macros: Vec::new(),
            shortcuts: [1, 126, 0, 0, 0, 0, 0, 0, 5, 117],
        }
    }
}
