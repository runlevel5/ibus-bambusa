//! Session configuration flags: the input-mode selector and the feature bits.

use bitflags::bitflags;

/// How composed text reaches the client. Values match the stored settings.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputMode {
    /// Show the word as preedit and commit it on a word break.
    Preedit = 1,
    /// Commit as you type and rewrite via surrounding-text deletion.
    SurroundingText = 2,
}

impl InputMode {
    /// Every mode, in the order a settings UI lists them.
    pub const ALL: [InputMode; 2] = [InputMode::Preedit, InputMode::SurroundingText];

    /// The integer this mode is stored as; the inverse of [`from_stored`].
    ///
    /// [`from_stored`]: InputMode::from_stored
    pub fn to_stored(self) -> i32 {
        self as i32
    }

    /// Map a stored integer to a mode. The original engine's other modes
    /// (3–7) are not supported and fall back to preedit.
    pub fn from_stored(value: i32) -> Self {
        match value {
            2 => InputMode::SurroundingText,
            _ => InputMode::Preedit,
        }
    }
}

bitflags! {
    /// Feature flags. Bit positions match the original engine so stored configs
    /// decode unchanged (deprecated bits are left as gaps).
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct SessionFlags: u32 {
        const AUTO_COMMIT_VN_NOT_MATCH = 1 << 0;
        const MACRO_ENABLED = 1 << 1;
        const SPELL_CHECK_ENABLED = 1 << 4;
        const AUTO_NON_VN_RESTORE = 1 << 5;
        const DD_FREE_STYLE = 1 << 6;
        const NO_UNDERLINE = 1 << 7;
        const SPELL_CHECK_WITH_RULES = 1 << 8;
        const SPELL_CHECK_WITH_DICTS = 1 << 9;
        const AUTO_COMMIT_WITH_DELAY = 1 << 10;
        const PREEDIT_ELIMINATION = 1 << 13;
        const AUTO_CAPITALIZE_MACRO = 1 << 15;
        const WORKAROUND_FB_MESSENGER = 1 << 19;
        const WORKAROUND_WPS = 1 << 20;
    }
}

impl SessionFlags {
    /// The default feature set (`IBstdFlags`).
    pub const STD: Self = Self::SPELL_CHECK_ENABLED
        .union(Self::SPELL_CHECK_WITH_RULES)
        .union(Self::AUTO_NON_VN_RESTORE)
        .union(Self::DD_FREE_STYLE)
        .union(Self::AUTO_CAPITALIZE_MACRO)
        .union(Self::NO_UNDERLINE)
        .union(Self::WORKAROUND_WPS);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsupported_modes_fall_back_to_preedit() {
        for stored in 3..=7 {
            assert_eq!(InputMode::from_stored(stored), InputMode::Preedit);
        }
        assert_eq!(InputMode::from_stored(1), InputMode::Preedit);
        assert_eq!(InputMode::from_stored(2), InputMode::SurroundingText);
        for mode in InputMode::ALL {
            assert_eq!(InputMode::from_stored(mode.to_stored()), mode);
        }
        assert_eq!(InputMode::from_stored(99), InputMode::Preedit);
    }

    #[test]
    fn std_flags_bits() {
        // Same numeric value the original engine's IBstdFlags resolves to.
        let expected = (1 << 4) | (1 << 8) | (1 << 5) | (1 << 6) | (1 << 15) | (1 << 7) | (1 << 20);
        assert_eq!(SessionFlags::STD.bits(), expected);
    }
}
