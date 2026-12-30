use bitflags::bitflags;

bitflags! {
    /// How a composition is rendered as text. With no flag set the text is
    /// the composed Vietnamese ([`Mode::VIETNAMESE`]).
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Mode: u32 {
        /// The keys as typed, with no composition applied. For
        /// [`process_key`](crate::BambusaEngine::process_key), take the key
        /// literally.
        const ENGLISH = 1 << 0;
        /// Leave tones off.
        const TONELESS = 1 << 1;
        /// Leave diacritical marks off.
        const MARKLESS = 1 << 2;
        const LOWERCASE = 1 << 3;
    }
}

impl Mode {
    /// Composed Vietnamese: no rendering flag set.
    pub const VIETNAMESE: Self = Self::empty();
}

bitflags! {
    /// Engine behaviour flags (tone marking and auto-correction).
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct EngineFlags: u32 {
        const FREE_TONE_MARKING = 1 << 0;
        const STD_TONE_STYLE = 1 << 1;
        const AUTO_CORRECT = 1 << 2;
    }
}

impl EngineFlags {
    /// The default flag set: free tone marking, standard tone style and
    /// auto-correction all enabled.
    pub const STD: Self = Self::FREE_TONE_MARKING
        .union(Self::STD_TONE_STYLE)
        .union(Self::AUTO_CORRECT);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vietnamese_is_the_absence_of_flags() {
        assert!(Mode::VIETNAMESE.is_empty());
        assert_eq!(Mode::VIETNAMESE | Mode::TONELESS, Mode::TONELESS);
        assert!(!Mode::VIETNAMESE.contains(Mode::ENGLISH));
    }

    #[test]
    fn engine_flag_values() {
        assert_eq!(EngineFlags::FREE_TONE_MARKING.bits(), 1);
        assert_eq!(EngineFlags::STD_TONE_STYLE.bits(), 2);
        assert_eq!(EngineFlags::AUTO_CORRECT.bits(), 4);
        assert_eq!(EngineFlags::STD.bits(), 7);
    }
}
