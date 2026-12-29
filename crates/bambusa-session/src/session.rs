//! The typing session: in-progress text is shown as preedit and committed on a
//! word break (or, in surrounding-text mode, rewritten in place as it changes).

use std::sync::Arc;

use bambusa_core::{
    BambusaEngine, Mode, encode, has_any_vietnamese_rune, has_any_vietnamese_vowel,
    is_word_break_symbol, parse_input_method,
};

use crate::action::Action;
use crate::config::Config;
use crate::dict::Dictionary;
use crate::flags::{IBFlags, InputMode};
use crate::key::{KeyEvent, Modifiers, keysyms};
use crate::macros::MacroTable;

/// Composes Vietnamese text from key events and says how to render it.
pub struct Session {
    engine: BambusaEngine,
    config: Config,
    macros: MacroTable,
    dictionary: Arc<Dictionary>,
}

impl Session {
    /// A session for `config`, falling back to Telex if its input method is
    /// unknown. `dictionary` backs `SPELL_CHECK_WITH_DICTS` and may be shared.
    pub fn new(config: Config, dictionary: Arc<Dictionary>) -> Self {
        let engine = build_engine(&config);
        let macros = build_macros(&config);
        Self {
            engine,
            config,
            macros,
            dictionary,
        }
    }

    /// The configuration in effect.
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Replace the configuration, e.g. after the user changed settings. Any
    /// in-progress composition is dropped, since it may not make sense under
    /// the new settings; the returned actions clear what the client is showing.
    pub fn set_config(&mut self, config: Config) -> Vec<Action> {
        if config.input_method != self.config.input_method
            || config.engine_flags != self.config.engine_flags
        {
            self.engine = build_engine(&config);
        }
        self.macros = build_macros(&config);
        self.config = config;
        self.reset()
    }

    /// Whether the active input mode needs the client's surrounding-text
    /// support (so the frontend can request it on focus).
    pub fn wants_surrounding_text(&self) -> bool {
        self.config.input_mode == InputMode::SurroundingText
    }

    /// Feed one key event. Returns whether the session handled the key (if
    /// not, the frontend passes it on to the client) and the actions to carry
    /// out, in order.
    pub fn process_key(&mut self, event: KeyEvent) -> (bool, Vec<Action>) {
        // Releases type nothing, and a modifier pressed mid-word (e.g. Shift
        // before a capital) must not end the composition.
        if event.released || keysyms::is_modifier(event.keysym) {
            return (false, Vec::new());
        }
        match self.config.input_mode {
            InputMode::Preedit => {}
            InputMode::SurroundingText => return self.process_key_surrounding(event),
            // Vietnamese is off: every key goes straight to the client.
            InputMode::Us => return (false, Vec::new()),
        }
        let keyval = event.keysym;
        // With Control/Alt/Super held, Backspace and Tab are shortcuts (delete
        // word, switch tab): they end the word like any other shortcut.
        let edits = event.modifiers.allows_text();
        let raw_key_len = self.raw_key_len();
        let key = char::from_u32(keyval).unwrap_or('\0');

        // Don't swallow special characters when there's nothing composed
        // (workaround for browser address bars and spreadsheets).
        if !self.engine.can_process_key(key)
            && raw_key_len == 0
            && !self.flags().contains(IBFlags::MACRO_ENABLED)
        {
            return (false, Vec::new());
        }

        if keyval == keysyms::BACKSPACE && edits {
            if self.rune_count() == 1 {
                return (true, self.commit_and_reset(""));
            }
            if raw_key_len > 0 {
                self.engine.remove_last_char(true);
                let preedit = self.preedit_string();
                return (true, self.update_preedit(&preedit));
            }
            return (false, Vec::new());
        }

        if keyval == keysyms::TAB && edits {
            if let Some(expansion) = self.macro_text() {
                return (true, self.commit_and_reset(&expansion));
            }
            let old_text = self.preedit_string();
            let composed = self.composed_string(&old_text);
            return (false, self.commit_and_reset(&composed));
        }

        let (new_text, is_word_break) = self.commit_text(event);
        let is_printable = self.is_printable_key(event.modifiers, keyval);
        if is_word_break {
            return (
                is_printable,
                self.commit_and_reset_for_word_break(&new_text, is_printable),
            );
        }
        (is_printable, self.update_preedit(&new_text))
    }

    /// Drop the in-progress composition (on focus change, or when the client
    /// resets its input context).
    pub fn reset(&mut self) -> Vec<Action> {
        self.engine.reset();
        vec![Action::HidePreedit]
    }

    fn flags(&self) -> IBFlags {
        self.config.ib_flags
    }

    fn encode_text(&self, text: &str) -> String {
        encode(&self.config.output_charset, text)
    }

    fn processed(&self, mode: Mode) -> String {
        self.engine.processed_string(mode)
    }

    fn raw_key_len(&self) -> usize {
        self.processed(Mode::ENGLISH | Mode::FULL_TEXT)
            .chars()
            .count()
    }

    fn rune_count(&self) -> usize {
        self.preedit_string().chars().count()
    }

    fn preedit_string(&self) -> String {
        if self.flags().contains(IBFlags::MACRO_ENABLED) {
            return self.processed(Mode::PUNCTUATION);
        }
        if self.should_fallback_to_english(true) {
            return self.processed(Mode::ENGLISH);
        }
        self.processed(Mode::VIETNAMESE)
    }

    fn bamboo_input_mode(&self) -> Mode {
        if self.should_fallback_to_english(false) {
            Mode::ENGLISH
        } else {
            Mode::VIETNAMESE
        }
    }

    fn should_fallback_to_english(&self, check_vn_rune: bool) -> bool {
        let f = self.flags();
        if !f.contains(IBFlags::AUTO_NON_VN_RESTORE) || !f.contains(IBFlags::SPELL_CHECK_ENABLED) {
            return false;
        }
        let vn_seq = self.processed(Mode::VIETNAMESE | Mode::LOWERCASE);
        if vn_seq.is_empty() {
            return false;
        }
        // Allow "dd" even outside a Vietnamese word — it's common in abbreviations.
        if f.contains(IBFlags::DD_FREE_STYLE)
            && !has_any_vietnamese_vowel(&vn_seq)
            && (vn_seq.ends_with('d') || vn_seq.contains('đ'))
        {
            return false;
        }
        if check_vn_rune && !has_any_vietnamese_rune(&vn_seq) {
            return false;
        }
        // While typing, validity is rule-based only — the dictionary needs a
        // complete word, so it is consulted at commit time (must_fallback).
        if !f.contains(IBFlags::SPELL_CHECK_WITH_RULES) {
            return false;
        }
        !self.engine.is_valid(false)
    }

    fn must_fallback_to_english(&self) -> bool {
        let f = self.flags();
        if !f.contains(IBFlags::AUTO_NON_VN_RESTORE) || !f.contains(IBFlags::SPELL_CHECK_ENABLED) {
            return false;
        }
        let vn_seq = self.processed(Mode::VIETNAMESE | Mode::LOWERCASE);
        if vn_seq.is_empty() {
            return false;
        }
        if f.contains(IBFlags::DD_FREE_STYLE) && vn_seq.contains('đ') {
            return false;
        }
        // The dictionary takes precedence: when enabled, a word must be a known
        // dictionary entry (syllable rules alone are not enough). With only rules
        // enabled, rule validation decides; with neither, nothing is restored.
        // A dictionary with no words (e.g. the file is missing) cannot judge
        // anything, so the rules stand in for it.
        let with_dicts = f.contains(IBFlags::SPELL_CHECK_WITH_DICTS);
        if with_dicts && !self.dictionary.is_empty() {
            !self.dictionary.contains(&vn_seq)
        } else if with_dicts || f.contains(IBFlags::SPELL_CHECK_WITH_RULES) {
            !self.engine.is_valid(true)
        } else {
            false
        }
    }

    fn composed_string(&self, old_text: &str) -> String {
        if has_any_vietnamese_rune(old_text) && self.must_fallback_to_english() {
            self.processed(Mode::ENGLISH)
        } else {
            old_text.to_string()
        }
    }

    fn is_printable_key(&self, modifiers: Modifiers, keyval: u32) -> bool {
        modifiers.allows_text() && self.is_valid_key_val(keyval)
    }

    fn is_valid_key_val(&self, keyval: u32) -> bool {
        let key = char::from_u32(keyval).unwrap_or('\0');
        if keyval == keysyms::BACKSPACE || is_word_break_symbol(key) {
            return true;
        }
        if keyval == keysyms::TAB && self.macro_text().is_some() {
            return true;
        }
        self.engine.can_process_key(key)
    }

    /// Map `[`/`]` to `{`/`}` (and back) for input methods that bind brackets.
    fn to_upper(&self, key: char) -> char {
        let mapped = match key {
            '[' => '{',
            ']' => '}',
            '{' => '[',
            '}' => ']',
            _ => return key,
        };
        if self.engine.input_method().appending_keys.contains(&key) {
            mapped
        } else {
            key
        }
    }

    /// Process one key into the composer and return `(text, is_word_break)`.
    fn commit_text(&mut self, event: KeyEvent) -> (String, bool) {
        let keyval = event.keysym;
        let key = char::from_u32(keyval).unwrap_or('\0');
        let is_printable = self.is_printable_key(event.modifiers, keyval);
        let old_text = self.preedit_string();

        if is_printable && self.engine.can_process_key(key) {
            let key = if event.modifiers.contains(Modifiers::CAPS_LOCK) {
                self.to_upper(key)
            } else {
                key
            };
            self.engine.process_key(key, self.bamboo_input_mode());

            if self.engine.input_method().appending_keys.contains(&key) {
                let new_text = if self.should_fallback_to_english(true) {
                    self.processed(Mode::ENGLISH)
                } else {
                    self.processed(Mode::VIETNAMESE)
                };
                let full_seq = self.processed(Mode::VIETNAMESE);
                if full_seq.ends_with(key) {
                    // e.g. `[[` -> `[`
                    let ret = self.preedit_string();
                    let is_wbs = ret.chars().last().is_some_and(is_word_break_symbol);
                    if is_wbs {
                        self.engine.remove_last_char(false);
                        self.engine.process_key(' ', Mode::ENGLISH);
                    }
                    return (ret, is_wbs);
                }
                if new_text.ends_with(key) {
                    // e.g. `f]` -> `f]`
                    let is_wbs = is_word_break_symbol(key);
                    if is_wbs {
                        self.engine.remove_last_char(false);
                        self.engine.process_key(' ', Mode::ENGLISH);
                    }
                    return (format!("{old_text}{key}"), is_wbs);
                }
                return (self.preedit_string(), false);
            }
            return (self.preedit_string(), false);
        }

        // Macro processing for keys the composer can't take: keep buffering while
        // the text is still a macro-key prefix, and expand once it is a full key.
        if self.flags().contains(IBFlags::MACRO_ENABLED) {
            let key_s = if is_printable {
                key.to_string()
            } else {
                String::new()
            };
            if is_printable && self.macros.has_prefix(&format!("{old_text}{key_s}")) {
                self.engine.process_key(key, Mode::ENGLISH);
                return (format!("{old_text}{key_s}"), false);
            }
            if self.macros.has_key(&old_text) {
                return (format!("{}{key_s}", self.expand_macro(&old_text)), true);
            }
        }

        (self.handle_non_vn_word(event), true)
    }

    /// Expand a macro key to its value, applying the typed key's case when
    /// auto-capitalize is on (all-lower → lower, all-upper → upper).
    fn expand_macro(&self, key: &str) -> String {
        let value = self.macros.get(key).unwrap_or_default().to_string();
        if !self.flags().contains(IBFlags::AUTO_CAPITALIZE_MACRO) {
            return value;
        }
        match macro_case(key) {
            MacroCase::AllLower => value.to_lowercase(),
            MacroCase::AllUpper => value.to_uppercase(),
            MacroCase::Mixed => value,
        }
    }

    /// The macro expansion for the current buffer, if it is a complete macro key.
    fn macro_text(&self) -> Option<String> {
        if !self.flags().contains(IBFlags::MACRO_ENABLED) {
            return None;
        }
        let text = self.processed(Mode::PUNCTUATION);
        self.macros.has_key(&text).then(|| self.expand_macro(&text))
    }

    fn handle_non_vn_word(&mut self, event: KeyEvent) -> String {
        let key = char::from_u32(event.keysym).unwrap_or('\0');
        let is_printable = self.is_printable_key(event.modifiers, event.keysym);
        let old_text = self.preedit_string();
        let key_s = if is_printable {
            key.to_string()
        } else {
            String::new()
        };

        if has_any_vietnamese_rune(&old_text) && self.must_fallback_to_english() {
            self.engine.restore_last_word(false);
            let new_text = self.processed(Mode::PUNCTUATION | Mode::ENGLISH) + &key_s;
            if is_printable {
                self.engine.process_key(key, Mode::ENGLISH);
            }
            return new_text;
        }
        if is_printable {
            self.engine.process_key(key, Mode::ENGLISH);
        }
        format!("{old_text}{key_s}")
    }

    fn update_preedit(&self, text: &str) -> Vec<Action> {
        let encoded = self.encode_text(text);
        let len = encoded.chars().count() as u32;
        if len == 0 {
            return vec![Action::HidePreedit];
        }
        vec![Action::UpdatePreedit {
            text: encoded,
            cursor_pos: len,
            visible: true,
            underline: !self.flags().contains(IBFlags::NO_UNDERLINE),
        }]
    }

    fn commit_and_reset(&mut self, s: &str) -> Vec<Action> {
        let mut actions = vec![Action::HidePreedit];
        let committed = self.encode_text(s);
        if !committed.is_empty() {
            actions.push(Action::CommitText(committed));
        }
        self.engine.reset();
        actions
    }

    fn commit_and_reset_for_word_break(&mut self, s: &str, is_word_break: bool) -> Vec<Action> {
        let committed = self.encode_text(s);
        let mut actions = Vec::new();
        // Some clients (e.g. FB Messenger) need the commit before the preedit
        // is hidden, or the first word is lost.
        if self.flags().contains(IBFlags::WORKAROUND_FB_MESSENGER) || is_word_break {
            if !committed.is_empty() {
                actions.push(Action::CommitText(committed));
            }
            actions.push(Action::HidePreedit);
        } else {
            actions.push(Action::HidePreedit);
            if !committed.is_empty() {
                actions.push(Action::CommitText(committed));
            }
        }
        self.engine.reset();
        actions
    }

    /// Surrounding-text delivery: instead of showing preedit, commit the
    /// composition incrementally and rewrite it via DeleteSurroundingText as it
    /// changes — for clients that handle surrounding text but not preedit well.
    fn process_key_surrounding(&mut self, event: KeyEvent) -> (bool, Vec<Action>) {
        let keyval = event.keysym;
        // With Control/Alt/Super held, Backspace and Tab are shortcuts (delete
        // word, switch tab): they end the word like any other shortcut.
        let edits = event.modifiers.allows_text();
        let raw_key_len = self.raw_key_len();
        let key = char::from_u32(keyval).unwrap_or('\0');
        // The text currently in the client equals the composition we last sent.
        let old_text = self.preedit_string();

        if !self.engine.can_process_key(key)
            && raw_key_len == 0
            && !self.flags().contains(IBFlags::MACRO_ENABLED)
        {
            return (false, Vec::new());
        }

        if keyval == keysyms::BACKSPACE && edits {
            if raw_key_len > 0 {
                self.engine.remove_last_char(true);
                let new_text = self.preedit_string();
                return (true, self.update_previous_text(&old_text, &new_text));
            }
            // Nothing composed: let the client delete a real character.
            return (false, Vec::new());
        }

        if keyval == keysyms::TAB && edits {
            self.engine.reset();
            return (false, Vec::new());
        }

        let (new_text, is_word_break) = self.commit_text(event);
        let is_printable = self.is_printable_key(event.modifiers, keyval);
        let actions = self.update_previous_text(&old_text, &new_text);
        if is_word_break {
            self.engine.reset();
        }
        (is_printable, actions)
    }

    /// Rewrite the client text from `old` to `new` (both composed): delete the
    /// changed trailing characters and commit the new ones, in the charset.
    fn update_previous_text(&self, old: &str, new: &str) -> Vec<Action> {
        let old_enc = self.encode_text(old);
        let new_enc = self.encode_text(new);
        let (suffix, n_backspace) = offset_runes(&new_enc, &old_enc);
        let mut actions = Vec::new();
        if n_backspace > 0 {
            actions.push(self.send_backspace(n_backspace));
        }
        if !suffix.is_empty() {
            actions.push(Action::CommitText(suffix.to_string()));
        }
        actions
    }

    /// Delete `n` characters before the cursor for the active input mode.
    fn send_backspace(&self, n: u32) -> Action {
        Action::DeleteSurroundingText {
            offset: -(n as i32),
            nchars: n,
        }
    }
}

/// Common-prefix diff: the differing suffix of `new`, and how many trailing
/// characters of `old` to delete to reach it.
fn offset_runes<'a>(new: &'a str, old: &str) -> (&'a str, u32) {
    // Walk both char streams in lockstep over their common prefix, without
    // collecting either into a `Vec<char>`. `split` is the byte offset in `new`
    // where the differing suffix begins; `matched` counts the shared prefix runes.
    let mut new_it = new.char_indices();
    let mut old_it = old.chars();
    let mut split = new.len();
    let mut matched = 0;
    loop {
        match (new_it.next(), old_it.next()) {
            (Some((_, nc)), Some(oc)) if nc == oc => matched += 1,
            (Some((i, _)), _) => {
                split = i;
                break;
            }
            (None, _) => break,
        }
    }
    // Every `old` rune past the common prefix must be deleted to reach `new`.
    let n_backspace = (old.chars().count() - matched) as u32;
    (&new[split..], n_backspace)
}

/// The composer for `config`, falling back to Telex if its input method is
/// unknown.
fn build_engine(config: &Config) -> BambusaEngine {
    let im = parse_input_method(&config.input_method)
        .or_else(|| parse_input_method("Telex"))
        .expect("Telex is a built-in input method");
    BambusaEngine::new(im, config.engine_flags)
}

/// Build the macro table for a config: the configured pairs when macros are
/// enabled, otherwise empty (auto-capitalize is preserved either way).
fn build_macros(config: &Config) -> MacroTable {
    let auto_cap = config.ib_flags.contains(IBFlags::AUTO_CAPITALIZE_MACRO);
    if config.ib_flags.contains(IBFlags::MACRO_ENABLED) {
        MacroTable::from_entries(&config.macros, auto_cap)
    } else {
        MacroTable::empty(auto_cap)
    }
}

enum MacroCase {
    AllLower,
    AllUpper,
    Mixed,
}

/// The letter case of a macro key, to mirror it onto the expansion.
fn macro_case(key: &str) -> MacroCase {
    let letters: Vec<char> = key.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.is_empty() {
        MacroCase::Mixed
    } else if letters.iter().all(|c| c.is_lowercase()) {
        MacroCase::AllLower
    } else if letters.iter().all(|c| c.is_uppercase()) {
        MacroCase::AllUpper
    } else {
        MacroCase::Mixed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPACE: u32 = 0x20;

    fn session_with(config: Config) -> Session {
        Session::new(config, Arc::new(Dictionary::empty()))
    }

    fn session() -> Session {
        session_with(Config::default())
    }

    /// Drive a string of ASCII keysyms and return the actions for the last key.
    fn type_keys(s: &mut Session, keys: &str) -> Vec<Action> {
        let mut last = Vec::new();
        for c in keys.chars() {
            let (_, actions) = s.process_key(KeyEvent::press(c as u32));
            last = actions;
        }
        last
    }

    fn preedit_of(actions: &[Action]) -> Option<&str> {
        actions.iter().find_map(|a| match a {
            Action::UpdatePreedit { text, .. } => Some(text.as_str()),
            _ => None,
        })
    }

    fn commits(actions: &[Action], expected: &str) -> bool {
        actions
            .iter()
            .any(|a| matches!(a, Action::CommitText(s) if s == expected))
    }

    #[test]
    fn composes_vietnamese_in_preedit() {
        let mut s = session();
        let actions = type_keys(&mut s, "tieesng");
        assert_eq!(preedit_of(&actions), Some("tiếng"));
    }

    #[test]
    fn commits_on_space() {
        let mut s = session();
        type_keys(&mut s, "Vieejt");
        let (_, actions) = s.process_key(KeyEvent::press(SPACE));
        assert!(commits(&actions, "Việt "));
    }

    #[test]
    fn backspace_edits_preedit() {
        let mut s = session();
        type_keys(&mut s, "vieejt"); // việt
        let (_, actions) = s.process_key(KeyEvent::press(keysyms::BACKSPACE));
        assert_eq!(preedit_of(&actions), Some("việ"));
    }

    #[test]
    fn key_releases_are_ignored() {
        let mut s = session();
        let (handled, actions) = s.process_key(KeyEvent {
            released: true,
            ..KeyEvent::press('a' as u32)
        });
        assert!(!handled);
        assert!(actions.is_empty());
    }

    #[test]
    fn modifier_presses_do_not_break_the_word() {
        let mut s = session();
        type_keys(&mut s, "vie");
        for keysym in [0xffe1, 0xffe5, 0xfe03] {
            // Shift_L, Caps_Lock, ISO_Level3_Shift
            assert_eq!(s.process_key(KeyEvent::press(keysym)), (false, Vec::new()));
        }
        let actions = type_keys(&mut s, "ejt");
        assert_eq!(preedit_of(&actions), Some("việt"));
    }

    #[test]
    fn shortcut_commits_the_composition_and_passes_through() {
        let mut s = session();
        type_keys(&mut s, "vieejt");
        let (handled, actions) = s.process_key(KeyEvent {
            modifiers: Modifiers::CONTROL,
            ..KeyEvent::press('a' as u32)
        });
        assert!(!handled);
        assert!(commits(&actions, "việt"));
    }

    #[test]
    fn non_vietnamese_falls_back_to_english() {
        // "catr" is invalid (hook tone can't sit on a final stop consonant),
        // so auto-restore shows the raw keystrokes instead of a bad syllable.
        let mut s = session();
        let actions = type_keys(&mut s, "catr");
        assert_eq!(preedit_of(&actions), Some("catr"));
    }

    #[test]
    fn disabling_spell_check_keeps_the_composition() {
        // "tools" composes to the invalid "tôls"; with spell-check on it is
        // restored to the raw keystrokes, and with it off the composed form is
        // kept — so the SPELL_CHECK_ENABLED gate is observable here.
        let actions_on = type_keys(&mut session(), "tools");
        assert_eq!(preedit_of(&actions_on), Some("tools"));

        let cfg = Config {
            ib_flags: IBFlags::STD.difference(IBFlags::SPELL_CHECK_ENABLED),
            ..Config::default()
        };
        let actions_off = type_keys(&mut session_with(cfg), "tools");
        assert_eq!(preedit_of(&actions_off), Some("tôls"));
    }

    #[test]
    fn dictionary_decides_at_commit_when_enabled() {
        let cfg = Config {
            ib_flags: IBFlags::STD | IBFlags::SPELL_CHECK_WITH_DICTS,
            ..Config::default()
        };

        // Not in the dictionary: restored to the raw keystrokes.
        let other = Arc::new(Dictionary::from_words(["nam"]));
        let mut unknown = Session::new(cfg.clone(), other);
        type_keys(&mut unknown, "vieejt");
        let (_, actions) = unknown.process_key(KeyEvent::press(SPACE));
        assert!(commits(&actions, "vieejt "));

        let dict = Arc::new(Dictionary::from_words(["việt"]));
        let mut known = Session::new(cfg, dict);
        type_keys(&mut known, "vieejt");
        let (_, actions) = known.process_key(KeyEvent::press(SPACE));
        assert!(commits(&actions, "việt "));
    }

    #[test]
    fn empty_dictionary_falls_back_to_rules() {
        let mut s = session_with(Config {
            ib_flags: IBFlags::STD | IBFlags::SPELL_CHECK_WITH_DICTS,
            ..Config::default()
        });
        type_keys(&mut s, "vieejt");
        let (_, actions) = s.process_key(KeyEvent::press(SPACE));
        assert!(commits(&actions, "việt "));
    }

    #[test]
    fn empty_dictionary_falls_back_to_rules_even_when_rules_are_off() {
        let mut flags = IBFlags::STD | IBFlags::SPELL_CHECK_WITH_DICTS;
        flags.remove(IBFlags::SPELL_CHECK_WITH_RULES);
        let mut s = session_with(Config {
            ib_flags: flags,
            ..Config::default()
        });
        type_keys(&mut s, "toolsf");
        let (_, actions) = s.process_key(KeyEvent::press(SPACE));
        assert!(commits(&actions, "toolsf "));
    }

    #[test]
    fn modified_backspace_and_tab_are_shortcuts() {
        for keysym in [keysyms::BACKSPACE, keysyms::TAB] {
            let mut s = session();
            type_keys(&mut s, "vieejt");
            let (handled, actions) = s.process_key(KeyEvent {
                modifiers: Modifiers::CONTROL,
                ..KeyEvent::press(keysym)
            });
            assert!(!handled);
            assert!(commits(&actions, "việt"));

            let mut s = session_with(Config {
                input_mode: InputMode::SurroundingText,
                ..Config::default()
            });
            type_keys(&mut s, "vieejt");
            let (handled, actions) = s.process_key(KeyEvent {
                modifiers: Modifiers::CONTROL,
                ..KeyEvent::press(keysym)
            });
            assert_eq!((handled, actions), (false, Vec::new()));
            // The word ended: the next key starts a new one.
            let actions = type_keys(&mut s, "a");
            assert_eq!(actions, vec![Action::CommitText("a".to_string())]);
        }
    }

    #[test]
    fn us_mode_passes_every_key_through() {
        let mut s = session_with(Config {
            input_mode: InputMode::Us,
            ..Config::default()
        });
        for c in "aa ".chars() {
            assert_eq!(
                s.process_key(KeyEvent::press(c as u32)),
                (false, Vec::new())
            );
        }
    }

    #[test]
    fn macro_expands_on_word_break() {
        let cfg = Config {
            ib_flags: (IBFlags::STD | IBFlags::MACRO_ENABLED)
                .difference(IBFlags::AUTO_CAPITALIZE_MACRO),
            ..Config::default()
        };
        let mut s = session_with(cfg);
        s.macros = MacroTable::from_pairs(&[("vn", "Vietnam")], false);
        type_keys(&mut s, "vn");
        let (_, actions) = s.process_key(KeyEvent::press(SPACE)); // space triggers expansion
        assert!(commits(&actions, "Vietnam "));
    }

    #[test]
    fn macro_auto_capitalizes_to_match_the_key() {
        let cfg = Config {
            ib_flags: IBFlags::STD | IBFlags::MACRO_ENABLED, // STD has AUTO_CAPITALIZE_MACRO
            ..Config::default()
        };
        let mut s = session_with(cfg);
        s.macros = MacroTable::from_pairs(&[("vn", "Vietnam")], true);
        assert_eq!(s.expand_macro("vn"), "vietnam"); // all-lower key → lower
        assert_eq!(s.expand_macro("VN"), "VIETNAM"); // all-upper key → upper
        assert_eq!(s.expand_macro("Vn"), "Vietnam"); // mixed → unchanged
    }

    #[test]
    fn set_config_switches_input_method_and_macros() {
        let mut s = session();
        s.set_config(Config {
            input_method: "VNI".to_string(),
            ib_flags: IBFlags::STD | IBFlags::MACRO_ENABLED,
            macros: vec![("vn".to_string(), "Vietnam".to_string())],
            ..Config::default()
        });
        assert_eq!(s.config().input_method, "VNI");
        assert_eq!(s.expand_macro("vn"), "vietnam");
        s.set_config(Config {
            input_method: "VNI".to_string(),
            ..Config::default()
        });
        let actions = type_keys(&mut s, "a1"); // VNI: 1 is the acute tone
        assert_eq!(preedit_of(&actions), Some("á"));
    }

    #[test]
    fn set_config_drops_the_composition_and_falls_back_to_telex() {
        let mut s = session_with(Config {
            input_method: "VNI".to_string(),
            ..Config::default()
        });
        type_keys(&mut s, "a1");
        let actions = s.set_config(Config {
            input_method: "No such method".to_string(),
            ..Config::default()
        });
        assert_eq!(actions, vec![Action::HidePreedit]);
        let actions = type_keys(&mut s, "as"); // Telex: s is the acute tone
        assert_eq!(preedit_of(&actions), Some("á"));
    }

    #[test]
    fn offset_runes_computes_diff() {
        assert_eq!(offset_runes("á", "a"), ("á", 1));
        assert_eq!(offset_runes("tiếng ", "tiếng"), (" ", 0));
        assert_eq!(offset_runes("", "a"), ("", 1));
        assert_eq!(offset_runes("abc", "abc"), ("", 0));
    }

    #[test]
    fn surrounding_text_rewrites_via_diff() {
        let cfg = Config {
            input_mode: InputMode::SurroundingText,
            ..Config::default()
        };
        let mut s = session_with(cfg);
        assert!(s.wants_surrounding_text());
        // Telex: 'a' commits "a"; 's' (acute) deletes it and commits "á".
        let (_, a1) = s.process_key(KeyEvent::press('a' as u32));
        let (_, a2) = s.process_key(KeyEvent::press('s' as u32));
        assert!(commits(&a1, "a"));
        assert!(
            a2.iter()
                .any(|x| matches!(x, Action::DeleteSurroundingText { nchars, .. } if *nchars == 1))
        );
        assert!(commits(&a2, "á"));
    }
}
