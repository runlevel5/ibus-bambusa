//! Key events as a session sees them: a keysym plus the modifiers that matter.

use bitflags::bitflags;

/// The keysyms a session reacts to by value. These are the X11/xkbcommon
/// keysym values, which IBus keyvals share; any other printable key is read as
/// its Unicode scalar value.
pub mod keysyms {
    pub const BACKSPACE: u32 = 0xff08;
    pub const TAB: u32 = 0xff09;

    /// Whether `keysym` is a modifier or lock key on its own (Shift, Control,
    /// Caps Lock, AltGr, Num Lock, ...) or no key at all, which types nothing
    /// by itself.
    pub fn is_modifier(keysym: u32) -> bool {
        matches!(
            keysym,
            0xffe1..=0xffee // Shift_L ..= Hyper_R
                | 0xfe01..=0xfe13 // ISO_Lock ..= ISO_Level5_Lock
                | 0xff2d..=0xff30 // Kana_Lock, Kana_Shift, Eisu_Shift, Eisu_toggle
                | 0xff14 // Scroll_Lock
                | 0xff7e // Mode_switch
                | 0xff7f // Num_Lock
                | 0x1008_ff01 // XF86ModeLock
                | 0x00ff_ffff // VoidSymbol
                | 0 // NoSymbol
        )
    }
}

bitflags! {
    /// Modifier state accompanying a key. Frontends translate their own
    /// modifier masks into these.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    pub struct Modifiers: u8 {
        const CAPS_LOCK = 1 << 0;
        const CONTROL = 1 << 1;
        const ALT = 1 << 2;
        /// Super, Hyper or Meta.
        const SUPER = 1 << 3;
        /// Frontend-specific marker for a key that must not produce text
        /// (e.g. an event the frontend itself forwarded).
        const IGNORED = 1 << 4;
    }
}

impl Modifiers {
    /// Modifiers that mean the key is a shortcut/command, not text input.
    const SUPPRESSING: Self = Self::CONTROL
        .union(Self::ALT)
        .union(Self::SUPER)
        .union(Self::IGNORED);

    /// Whether this modifier state allows the key to produce text.
    pub fn allows_text(self) -> bool {
        !self.intersects(Self::SUPPRESSING)
    }
}

/// A key press or release.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyEvent {
    pub keysym: u32,
    pub modifiers: Modifiers,
    /// Whether this is a key release (which sessions ignore).
    pub released: bool,
}

impl KeyEvent {
    /// A key press with no modifiers held.
    pub fn press(keysym: u32) -> Self {
        Self {
            keysym,
            modifiers: Modifiers::empty(),
            released: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_modifiers_suppress_text() {
        assert!(Modifiers::empty().allows_text());
        assert!(Modifiers::CAPS_LOCK.allows_text());
        for m in [
            Modifiers::CONTROL,
            Modifiers::ALT,
            Modifiers::SUPER,
            Modifiers::IGNORED,
        ] {
            assert!(!(m | Modifiers::CAPS_LOCK).allows_text());
        }
    }
}
