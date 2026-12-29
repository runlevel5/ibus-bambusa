//! The IBus face of a typing session: translates IBus key events into
//! [`bambusa_session`] key events and the session's actions into IBus signals,
//! and adds the IBus-only parts (settings reload on focus, the "Preferences"
//! property).

use std::sync::Arc;

use bambusa_session::{Action as SessionAction, Config, Dictionary, KeyEvent, Modifiers, Session};
use ibus_zbus::{Action, EngineHandler, IBusPropList, IBusProperty};

use crate::i18n::gettext;
use crate::keysyms;

/// Composes Vietnamese text and renders it through IBus preedit.
pub struct PreeditHandler {
    session: Session,
}

impl PreeditHandler {
    pub fn new(config: Config, dictionary: Arc<Dictionary>) -> Self {
        Self {
            session: Session::new(config, dictionary),
        }
    }

    /// Re-read settings from disk so changes made in the preferences GUI take
    /// effect on the next focus, without restarting IBus. The input method is
    /// fixed by the engine name (not the stored settings), so it is preserved.
    fn reload_config(&mut self) {
        let mut fresh = bambusa_config::load();
        fresh
            .input_method
            .clone_from(&self.session.config().input_method);
        // The caller resets the client's view, so the actions are not needed.
        let _ = self.session.set_config(fresh);
    }

    /// The property panel: a single "Preferences" button shown in the GNOME
    /// input menu. Activating it launches the setup GUI.
    fn setup_property(&self) -> Action {
        let prefs = IBusProperty::normal("setup", &gettext("Preferences"));
        Action::RegisterProperties(Box::new(IBusPropList::new(vec![prefs])))
    }

    /// Launch the preferences GUI, which lives next to this binary.
    fn spawn_setup(&self) {
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
            && let Ok(mut child) =
                std::process::Command::new(dir.join("ibus-setup-bambusa")).spawn()
        {
            // The GUI is single-instance, so a repeat launch hands off and exits
            // immediately; reap it in the background so it does not linger as a
            // zombie (and the long-lived primary is reaped when its window closes).
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
    }
}

/// An IBus key event as the session sees it.
fn key_event(keyval: u32, state: u32) -> KeyEvent {
    let mut modifiers = Modifiers::empty();
    for (mask, modifier) in [
        (keysyms::LOCK_MASK, Modifiers::CAPS_LOCK),
        (keysyms::CONTROL_MASK, Modifiers::CONTROL),
        (keysyms::MOD1_MASK, Modifiers::ALT),
        (
            keysyms::MOD4_MASK | keysyms::SUPER_MASK | keysyms::HYPER_MASK | keysyms::META_MASK,
            Modifiers::SUPER,
        ),
        (keysyms::IGNORED_MASK, Modifiers::IGNORED),
    ] {
        modifiers.set(modifier, state & mask != 0);
    }
    KeyEvent {
        keysym: keyval,
        modifiers,
        released: state & keysyms::RELEASE_MASK != 0,
    }
}

/// The IBus signals for a session's actions. Hiding the preedit also hides the
/// auxiliary text and lookup table, as IBus engines conventionally do.
fn to_ibus(actions: Vec<SessionAction>) -> Vec<Action> {
    let mut out = Vec::with_capacity(actions.len() + 2);
    for action in actions {
        match action {
            SessionAction::CommitText(text) => out.push(Action::CommitText(text)),
            SessionAction::UpdatePreedit {
                text,
                cursor_pos,
                visible,
                underline,
            } => out.push(Action::UpdatePreedit {
                text,
                cursor_pos,
                visible,
                underline,
            }),
            SessionAction::HidePreedit => {
                out.push(Action::HidePreedit);
                out.push(Action::HideAuxiliaryText);
                out.push(Action::HideLookupTable);
            }
            SessionAction::DeleteSurroundingText { offset, nchars } => {
                out.push(Action::DeleteSurroundingText { offset, nchars });
            }
        }
    }
    out
}

impl EngineHandler for PreeditHandler {
    fn process_key_event(&mut self, keyval: u32, _keycode: u32, state: u32) -> (bool, Vec<Action>) {
        let (handled, actions) = self.session.process_key(key_event(keyval, state));
        (handled, to_ibus(actions))
    }

    fn focus_in(&mut self) -> Vec<Action> {
        self.reload_config();
        let mut actions = vec![self.setup_property()];
        if self.session.wants_surrounding_text() {
            actions.push(Action::RequireSurroundingText);
        }
        actions.append(&mut self.reset());
        actions
    }

    fn focus_out(&mut self) -> Vec<Action> {
        self.reset()
    }

    fn reset(&mut self) -> Vec<Action> {
        to_ibus(self.session.reset())
    }

    fn property_activate(&mut self, name: String, _state: u32) -> Vec<Action> {
        if name == "setup" {
            self.spawn_setup();
        }
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn handler() -> PreeditHandler {
        PreeditHandler::new(Config::default(), Arc::new(Dictionary::empty()))
    }

    #[test]
    fn translates_ibus_modifier_state() {
        assert_eq!(key_event(0x61, 0), KeyEvent::press(0x61));
        assert!(key_event(0x61, keysyms::RELEASE_MASK).released);
        assert_eq!(
            key_event(0x61, keysyms::LOCK_MASK | keysyms::CONTROL_MASK).modifiers,
            Modifiers::CAPS_LOCK | Modifiers::CONTROL
        );
        for mask in [
            keysyms::MOD4_MASK,
            keysyms::SUPER_MASK,
            keysyms::HYPER_MASK,
            keysyms::META_MASK,
        ] {
            assert_eq!(key_event(0x61, mask).modifiers, Modifiers::SUPER);
        }
        assert_eq!(
            key_event(0x61, keysyms::FORWARD_MASK).modifiers,
            Modifiers::IGNORED
        );
    }

    #[test]
    fn composes_and_commits_through_ibus_actions() {
        let mut h = handler();
        let mut last = Vec::new();
        for c in "vieejt".chars() {
            last = h.process_key_event(c as u32, 0, 0).1;
        }
        assert!(matches!(
            &last[..],
            [Action::UpdatePreedit { text, .. }] if text == "việt"
        ));

        let (handled, actions) = h.process_key_event(0x20, 0, 0); // space
        assert!(handled);
        assert!(matches!(
            &actions[..],
            [
                Action::CommitText(s),
                Action::HidePreedit,
                Action::HideAuxiliaryText,
                Action::HideLookupTable
            ] if s == "việt "
        ));
    }

    #[test]
    fn reset_hides_preedit_and_popups() {
        assert!(matches!(
            &handler().reset()[..],
            [
                Action::HidePreedit,
                Action::HideAuxiliaryText,
                Action::HideLookupTable
            ]
        ));
    }
}
