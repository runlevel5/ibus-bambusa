//! The keyboard layout the compositor hands the grab: turns key codes into the
//! key events a session reads.

use bambusa_session::{KeyEvent, Modifiers};
use xkbcommon::xkb;

/// Wayland key codes are evdev codes; XKB key codes are those plus eight.
const EVDEV_OFFSET: u32 = 8;

pub struct Keyboard {
    state: xkb::State,
}

impl Keyboard {
    /// Compile an XKB keymap in the text format; `None` if it is not valid.
    pub fn from_keymap(keymap: &str) -> Option<Self> {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let keymap = xkb::Keymap::new_from_string(
            &context,
            keymap.to_string(),
            xkb::KEYMAP_FORMAT_TEXT_V1,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )?;
        Some(Self {
            state: xkb::State::new(&keymap),
        })
    }

    /// Take the modifier and layout state the compositor reports.
    pub fn set_modifiers(&mut self, depressed: u32, latched: u32, locked: u32, group: u32) {
        self.state
            .update_mask(depressed, latched, locked, 0, 0, group);
    }

    /// A press of `key` under the current modifiers.
    pub fn press(&self, key: u32) -> KeyEvent {
        let active = |name| {
            self.state
                .mod_name_is_active(name, xkb::STATE_MODS_EFFECTIVE)
        };
        let mut modifiers = Modifiers::empty();
        modifiers.set(Modifiers::CAPS_LOCK, active(xkb::MOD_NAME_CAPS));
        modifiers.set(Modifiers::CONTROL, active(xkb::MOD_NAME_CTRL));
        modifiers.set(Modifiers::ALT, active(xkb::MOD_NAME_ALT));
        modifiers.set(Modifiers::SUPER, active(xkb::MOD_NAME_LOGO));
        KeyEvent {
            keysym: self.state.key_get_one_sym(keycode(key)).raw(),
            modifiers,
            released: false,
        }
    }

    /// Whether holding `key` repeats it.
    pub fn repeats(&self, key: u32) -> bool {
        self.state.get_keymap().key_repeats(keycode(key))
    }
}

fn keycode(key: u32) -> xkb::Keycode {
    xkb::Keycode::new(key + EVDEV_OFFSET)
}

#[cfg(test)]
mod tests {
    use super::*;

    // evdev key codes
    const KEY_A: u32 = 30;
    const KEY_BACKSPACE: u32 = 14;
    const KEY_LEFTSHIFT: u32 = 42;

    /// The US layout, compiled from its text form as the compositor sends it.
    fn keyboard() -> (Keyboard, xkb::Keymap) {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let keymap = xkb::Keymap::new_from_names(
            &context,
            "",
            "",
            "us",
            "",
            None,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )
        .expect("the us layout is installed");
        let text = keymap.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1);
        (Keyboard::from_keymap(&text).unwrap(), keymap)
    }

    fn mask(keymap: &xkb::Keymap, name: &str) -> u32 {
        1 << keymap.mod_get_index(name)
    }

    #[test]
    fn reads_keysyms_and_modifiers() {
        let (mut kb, keymap) = keyboard();
        assert_eq!(kb.press(KEY_A), KeyEvent::press(0x61));
        assert_eq!(kb.press(KEY_BACKSPACE).keysym, 0xff08);

        kb.set_modifiers(mask(&keymap, xkb::MOD_NAME_SHIFT), 0, 0, 0);
        assert_eq!(kb.press(KEY_A), KeyEvent::press(0x41));

        kb.set_modifiers(0, 0, mask(&keymap, xkb::MOD_NAME_CAPS), 0);
        let event = kb.press(KEY_A);
        assert_eq!(
            (event.keysym, event.modifiers),
            (0x41, Modifiers::CAPS_LOCK)
        );

        kb.set_modifiers(
            mask(&keymap, xkb::MOD_NAME_CTRL) | mask(&keymap, xkb::MOD_NAME_LOGO),
            0,
            0,
            0,
        );
        assert_eq!(
            kb.press(KEY_A).modifiers,
            Modifiers::CONTROL | Modifiers::SUPER
        );
    }

    #[test]
    fn modifiers_do_not_repeat() {
        let (kb, _) = keyboard();
        assert!(kb.repeats(KEY_A));
        assert!(!kb.repeats(KEY_LEFTSHIFT));
    }

    #[test]
    fn rejects_a_broken_keymap() {
        assert!(Keyboard::from_keymap("not a keymap").is_none());
    }
}
