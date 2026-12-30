//! The typing session: in-progress text is shown as preedit and committed on a
//! word break (or, in surrounding-text mode, rewritten in place as it changes).

use std::sync::Arc;

use bambusa_core::{
    BambusaEngine, Charset, Mode, has_any_vietnamese_rune, has_any_vietnamese_vowel,
    is_word_break_symbol, parse_input_method,
};

use crate::action::Action;
use crate::config::Config;
use crate::dict::Dictionary;
use crate::flags::{InputMode, SessionFlags};
use crate::key::{KeyEvent, Modifiers, keysyms};
use crate::macros::MacroTable;

/// Composes Vietnamese text from key events and says how to render it.
pub struct Session {
    engine: BambusaEngine,
    /// The output charset `config` names, looked up once.
    charset: Charset,
    config: Config,
    macros: MacroTable,
    dictionary: Arc<Dictionary>,
}

impl Session {
    /// A session for `config`, falling back to Telex if its input method is
    /// unknown and to Unicode if its output charset is. `dictionary` backs `SPELL_CHECK_WITH_DICTS` and may be shared.
    pub fn new(config: Config, dictionary: Arc<Dictionary>) -> Self {
        let engine = build_engine(&config);
        let macros = build_macros(&config);
        Self {
            engine,
            charset: resolve_charset(&config),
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
    #[must_use]
    pub fn set_config(&mut self, config: Config) -> Vec<Action> {
        // Settings are re-read on every focus and rarely differ.
        if config != self.config {
            if config.input_method != self.config.input_method
                || config.engine_flags != self.config.engine_flags
            {
                self.engine = build_engine(&config);
            }
            self.charset = resolve_charset(&config);
            self.macros = build_macros(&config);
            self.config = config;
        }
        self.reset()
    }

    /// Whether the active input mode needs the client's surrounding-text
    /// support (so the frontend can request it on focus).
    pub fn wants_surrounding_text(&self) -> bool {
        self.config.input_mode == InputMode::SurroundingText
    }

    /// Feed one key event. Returns whether the session handled the key (if
    /// not, the frontend passes it on to the client) and the actions to carry
    /// out, in order. A key can be unhandled and still come with actions: a
    /// shortcut mid-word commits the word, then goes to the client.
    #[must_use]
    pub fn process_key(&mut self, event: KeyEvent) -> (bool, Vec<Action>) {
        // Releases type nothing, and a modifier pressed mid-word (e.g. Shift
        // before a capital) must not end the composition.
        if event.released || keysyms::is_modifier(event.keysym) {
            return PASS_THROUGH;
        }
        let typed = self.classify(event);
        let composing = self.is_composing();
        // Don't swallow special characters when there's nothing composed
        // (workaround for browser address bars and spreadsheets).
        if !typed.composable && !composing && !self.flags().contains(SessionFlags::MACRO_ENABLED) {
            return PASS_THROUGH;
        }
        // With Control/Alt/Super held, Backspace and Tab are shortcuts (delete
        // word, switch tab): they end the word like any other shortcut.
        let edit = if event.modifiers.allows_text() {
            match event.keysym {
                keysyms::BACKSPACE => Some(Edit::Backspace),
                keysyms::TAB => Some(Edit::Tab),
                _ => None,
            }
        } else {
            None
        };
        match self.config.input_mode {
            InputMode::Preedit => self.key_in_preedit(typed, edit, composing),
            InputMode::SurroundingText => self.key_in_surrounding_text(typed, edit, composing),
        }
    }

    /// Drop the in-progress composition (on focus change, or when the client
    /// resets its input context). The actions clear what the client shows.
    #[must_use]
    pub fn reset(&mut self) -> Vec<Action> {
        self.engine.reset();
        vec![Action::HidePreedit]
    }

    fn flags(&self) -> SessionFlags {
        self.config.flags
    }

    fn encode_text(&self, text: &str) -> String {
        self.charset.encode(text).into_owned()
    }

    /// The last word, rendered under `mode`.
    fn processed(&self, mode: Mode) -> String {
        self.engine.last_word(mode)
    }

    /// The text a macro key is matched against: everything since the last
    /// space, as Vietnamese, since a macro key may contain punctuation.
    fn macro_buffer(&self) -> String {
        self.engine.last_word_with_punctuation(Mode::VIETNAMESE)
    }

    /// Whether any keystrokes are held in the composer.
    fn is_composing(&self) -> bool {
        !self.engine.full_text(Mode::ENGLISH).is_empty()
    }

    /// What `event` means to the composer. This depends only on the key and
    /// the input method, not on what has been typed so far.
    fn classify(&self, event: KeyEvent) -> Typed {
        let ch = event.to_char();
        let composable = ch.is_some_and(|c| self.engine.can_process_key(c));
        let produces_text =
            event.modifiers.allows_text() && (composable || ch.is_some_and(is_word_break_symbol));
        Typed {
            text: ch.filter(|_| produces_text),
            composable,
            caps_lock: event.modifiers.contains(Modifiers::CAPS_LOCK),
        }
    }

    /// Preedit delivery: show the word as preedit and commit it on a word
    /// break.
    fn key_in_preedit(
        &mut self,
        typed: Typed,
        edit: Option<Edit>,
        composing: bool,
    ) -> (bool, Vec<Action>) {
        match edit {
            Some(Edit::Backspace) => {
                if self.word_text().chars().count() == 1 {
                    return (true, self.commit_and_reset("", CommitOrder::HideFirst));
                }
                if !composing {
                    return PASS_THROUGH;
                }
                self.engine.remove_last_char();
                let word = self.word_text();
                return (true, self.update_preedit(&word));
            }
            Some(Edit::Tab) => {
                if let Some(expansion) = self.macro_expansion() {
                    return (
                        true,
                        self.commit_and_reset(&expansion, CommitOrder::HideFirst),
                    );
                }
                // No macro: commit the word and let the client have the Tab.
                let word = self.finished_word(self.word_text());
                return (false, self.commit_and_reset(&word, CommitOrder::HideFirst));
            }
            None => {}
        }

        let (text, word_break) = self.compose_key(typed, None);
        let produced_text = typed.text.is_some();
        let actions = if word_break {
            // A key that types something is committed before the preedit is
            // hidden; some clients (e.g. FB Messenger) need that order for
            // every commit, or the first word is lost.
            let order =
                if produced_text || self.flags().contains(SessionFlags::WORKAROUND_FB_MESSENGER) {
                    CommitOrder::CommitFirst
                } else {
                    CommitOrder::HideFirst
                };
            self.commit_and_reset(&text, order)
        } else {
            self.update_preedit(&text)
        };
        (produced_text, actions)
    }

    /// Surrounding-text delivery: instead of showing preedit, commit the
    /// composition incrementally and rewrite it via DeleteSurroundingText as it
    /// changes — for clients that handle surrounding text but not preedit well.
    fn key_in_surrounding_text(
        &mut self,
        typed: Typed,
        edit: Option<Edit>,
        composing: bool,
    ) -> (bool, Vec<Action>) {
        match edit {
            Some(Edit::Backspace) if composing => {
                // The text in the client equals the word we last sent.
                let before = self.word_text();
                self.engine.remove_last_char();
                let after = self.word_text();
                return (true, self.rewrite_client_text(&before, &after));
            }
            // Nothing composed: let the client delete a real character.
            Some(Edit::Backspace) => return PASS_THROUGH,
            Some(Edit::Tab) => {
                self.engine.reset();
                return PASS_THROUGH;
            }
            None => {}
        }

        let before = self.word_text();
        let (after, word_break) = self.compose_key(typed, Some(before.clone()));
        let actions = self.rewrite_client_text(&before, &after);
        if word_break {
            self.engine.reset();
        }
        (typed.text.is_some(), actions)
    }

    /// The word as the user should see it: the macro buffer when macros are
    /// on, the raw keystrokes when it does not look Vietnamese, otherwise the
    /// composed Vietnamese.
    fn word_text(&self) -> String {
        if self.flags().contains(SessionFlags::MACRO_ENABLED) {
            return self.macro_buffer();
        }
        if self.shows_as_english() {
            return self.processed(Mode::ENGLISH);
        }
        self.processed(Mode::VIETNAMESE)
    }

    /// The mode to feed the next key in: once the word cannot be Vietnamese,
    /// keys are appended as typed.
    fn compose_mode(&self) -> Mode {
        if self.breaks_spelling_rules(false) {
            Mode::ENGLISH
        } else {
            Mode::VIETNAMESE
        }
    }

    /// Whether to display the word as its raw keystrokes: it has picked up a
    /// Vietnamese mark or tone but breaks the spelling rules.
    fn shows_as_english(&self) -> bool {
        self.breaks_spelling_rules(true)
    }

    /// The lowercase Vietnamese form of the word, if restoring non-Vietnamese
    /// words is on and there is a word to check.
    fn spell_check_subject(&self) -> Option<String> {
        let f = self.flags();
        if !f.contains(SessionFlags::AUTO_NON_VN_RESTORE)
            || !f.contains(SessionFlags::SPELL_CHECK_ENABLED)
        {
            return None;
        }
        let word = self.processed(Mode::VIETNAMESE | Mode::LOWERCASE);
        (!word.is_empty()).then_some(word)
    }

    /// The while-typing check: whether the unfinished word already breaks the
    /// syllable rules. With `only_if_marked`, a word with no Vietnamese mark or
    /// tone yet is left alone (it would look the same either way).
    fn breaks_spelling_rules(&self, only_if_marked: bool) -> bool {
        let Some(word) = self.spell_check_subject() else {
            return false;
        };
        let f = self.flags();
        // Allow "dd" even outside a Vietnamese word — it's common in abbreviations.
        if f.contains(SessionFlags::DD_FREE_STYLE)
            && !has_any_vietnamese_vowel(&word)
            && (word.ends_with('d') || word.contains('đ'))
        {
            return false;
        }
        if only_if_marked && !has_any_vietnamese_rune(&word) {
            return false;
        }
        // While typing, validity is rule-based only — the dictionary needs a
        // complete word, so it is consulted when the word ends.
        if !f.contains(SessionFlags::SPELL_CHECK_WITH_RULES) {
            return false;
        }
        !self.engine.is_valid_so_far()
    }

    /// The end-of-word check: whether the finished word is not Vietnamese and
    /// should be restored to its raw keystrokes.
    fn is_not_vietnamese(&self) -> bool {
        let Some(word) = self.spell_check_subject() else {
            return false;
        };
        let f = self.flags();
        if f.contains(SessionFlags::DD_FREE_STYLE) && word.contains('đ') {
            return false;
        }
        // The dictionary takes precedence: when enabled, a word must be a known
        // dictionary entry (syllable rules alone are not enough). With only rules
        // enabled, rule validation decides; with neither, nothing is restored.
        // A dictionary with no words (e.g. the file is missing) cannot judge
        // anything, so the rules stand in for it.
        let with_dicts = f.contains(SessionFlags::SPELL_CHECK_WITH_DICTS);
        if with_dicts && !self.dictionary.is_empty() {
            !self.dictionary.contains(&word)
        } else if with_dicts || f.contains(SessionFlags::SPELL_CHECK_WITH_RULES) {
            !self.engine.is_valid_word()
        } else {
            false
        }
    }

    /// `word` as it should be committed: restored to the raw keystrokes if it
    /// turned out not to be Vietnamese.
    fn finished_word(&self, word: String) -> String {
        if has_any_vietnamese_rune(&word) && self.is_not_vietnamese() {
            self.processed(Mode::ENGLISH)
        } else {
            word
        }
    }

    /// With Caps Lock on, input methods that bind the bracket keys see them
    /// swapped with their shifted forms (`[` ↔ `{`, `]` ↔ `}`).
    fn swap_brackets(&self, key: char) -> char {
        let swapped = match key {
            '[' => '{',
            ']' => '}',
            '{' => '[',
            '}' => ']',
            _ => return key,
        };
        if self.engine.input_method().appending_keys.contains(&key) {
            swapped
        } else {
            key
        }
    }

    /// Feed one key to the composer. Returns the word text afterwards and
    /// whether the key ended the word. `before` is the word text before the
    /// key, if the caller already has it.
    fn compose_key(&mut self, typed: Typed, mut before: Option<String>) -> (String, bool) {
        if let Some(key) = typed.text
            && typed.composable
        {
            let key = if typed.caps_lock {
                self.swap_brackets(key)
            } else {
                key
            };
            // A key that types a letter by itself (e.g. `[` for `ơ` in Telex 2)
            // can end up literal, which needs the text from before it.
            let appends = self.engine.input_method().appending_keys.contains(&key);
            if appends && before.is_none() {
                before = Some(self.word_text());
            }
            self.engine.process_key(key, self.compose_mode());

            if appends {
                if self.processed(Mode::VIETNAMESE).ends_with(key) {
                    // Typed twice, the key undoes its letter: `[[` -> `[`.
                    let text = self.word_text();
                    let word_break = text.chars().last().is_some_and(is_word_break_symbol);
                    if word_break {
                        self.start_new_word();
                    }
                    return (text, word_break);
                }
                if self.shows_as_english() && self.processed(Mode::ENGLISH).ends_with(key) {
                    // After a non-Vietnamese word the key stays literal: `f]` -> `f]`.
                    let word_break = is_word_break_symbol(key);
                    if word_break {
                        self.start_new_word();
                    }
                    return (format!("{}{key}", before.unwrap_or_default()), word_break);
                }
            }
            return (self.word_text(), false);
        }

        let before = before.unwrap_or_else(|| self.word_text());
        // A key the composer can't take: keep buffering while the text is still
        // the start of a macro key, and expand once it is a whole one.
        if self.flags().contains(SessionFlags::MACRO_ENABLED) {
            if let Some(key) = typed.text {
                let buffered = format!("{before}{key}");
                if self.macros.has_prefix(&buffered) {
                    self.engine.process_key(key, Mode::ENGLISH);
                    return (buffered, false);
                }
            }
            if let Some(mut expansion) = self.macros.expand(&before) {
                expansion.extend(typed.text);
                return (expansion, true);
            }
        }
        (self.end_word(typed, &before), true)
    }

    /// Mark a word boundary in the composer after a literal bracket key, so
    /// the next key starts a new word.
    fn start_new_word(&mut self) {
        self.engine.pop_last_char();
        self.engine.process_key(' ', Mode::ENGLISH);
    }

    /// The macro expansion for the current buffer, if it is a whole macro key.
    fn macro_expansion(&self) -> Option<String> {
        if !self.flags().contains(SessionFlags::MACRO_ENABLED) {
            return None;
        }
        self.macros.expand(&self.macro_buffer())
    }

    /// End the word on a key the composer can't take. Returns the text to
    /// commit: the word (restored to raw keystrokes if it is not Vietnamese)
    /// followed by the key, if it types anything.
    fn end_word(&mut self, typed: Typed, before: &str) -> String {
        let mut text = if has_any_vietnamese_rune(before) && self.is_not_vietnamese() {
            self.engine.restore_last_word();
            self.macro_buffer()
        } else {
            before.to_string()
        };
        if let Some(key) = typed.text {
            self.engine.process_key(key, Mode::ENGLISH);
            text.push(key);
        }
        text
    }

    fn update_preedit(&self, text: &str) -> Vec<Action> {
        let text = self.encode_text(text);
        if text.is_empty() {
            return vec![Action::HidePreedit];
        }
        vec![Action::UpdatePreedit {
            text,
            underline: !self.flags().contains(SessionFlags::NO_UNDERLINE),
        }]
    }

    /// Commit `text` (if any), hide the preedit and clear the composer.
    fn commit_and_reset(&mut self, text: &str, order: CommitOrder) -> Vec<Action> {
        let commit = Some(self.encode_text(text))
            .filter(|t| !t.is_empty())
            .map(Action::CommitText);
        self.engine.reset();
        let hide = Some(Action::HidePreedit);
        match order {
            CommitOrder::CommitFirst => commit.into_iter().chain(hide).collect(),
            CommitOrder::HideFirst => hide.into_iter().chain(commit).collect(),
        }
    }

    /// Rewrite the client's text from `old` to `new`: delete the trailing
    /// characters that changed and commit the new ones, in the output charset.
    fn rewrite_client_text(&self, old: &str, new: &str) -> Vec<Action> {
        let old = self.encode_text(old);
        let new = self.encode_text(new);
        let (n_delete, suffix) = diff_suffix(&old, &new);
        let mut actions = Vec::new();
        if n_delete > 0 {
            actions.push(Action::DeleteSurroundingText {
                offset: -(n_delete as i32),
                nchars: n_delete,
            });
        }
        if !suffix.is_empty() {
            actions.push(Action::CommitText(suffix.to_string()));
        }
        actions
    }
}

/// The result for a key the session leaves to the client untouched.
const PASS_THROUGH: (bool, Vec<Action>) = (false, Vec::new());

/// A key as the composer sees it.
#[derive(Clone, Copy)]
struct Typed {
    /// The character the key types, if it types one: a key the composer takes
    /// or a word-break symbol, with no Control/Alt/Super held.
    text: Option<char>,
    /// Whether the composer takes the key (a letter or one of the input
    /// method's keys), whatever modifiers are held.
    composable: bool,
    caps_lock: bool,
}

/// Backspace or Tab pressed without a command modifier.
#[derive(Clone, Copy)]
enum Edit {
    Backspace,
    Tab,
}

/// The order of the commit and the preedit hide when a word ends.
#[derive(Clone, Copy)]
enum CommitOrder {
    HideFirst,
    CommitFirst,
}

/// Common-prefix diff: how many trailing characters of `old` to delete, and
/// the suffix of `new` to add, to turn `old` into `new`.
fn diff_suffix<'a>(old: &str, new: &'a str) -> (u32, &'a str) {
    // Walk both char streams in lockstep over their common prefix. `split` is
    // the byte offset in `new` where the differing suffix begins; `matched`
    // counts the shared prefix characters.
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
    // Every `old` character past the common prefix must be deleted.
    let n_delete = (old.chars().count() - matched) as u32;
    (n_delete, &new[split..])
}

/// The composer for `config`, falling back to Telex if its input method is
/// unknown.
fn build_engine(config: &Config) -> BambusaEngine {
    let im = parse_input_method(&config.input_method)
        .or_else(|| parse_input_method("Telex"))
        .expect("Telex is a built-in input method");
    BambusaEngine::new(im, config.engine_flags)
}

/// The output charset `config` names, falling back to Unicode if it is
/// unknown.
fn resolve_charset(config: &Config) -> Charset {
    Charset::from_name(&config.output_charset).unwrap_or_default()
}

/// Build the macro table for a config: the configured pairs when macros are
/// enabled, otherwise empty (auto-capitalize is preserved either way).
fn build_macros(config: &Config) -> MacroTable {
    let auto_cap = config.flags.contains(SessionFlags::AUTO_CAPITALIZE_MACRO);
    if config.flags.contains(SessionFlags::MACRO_ENABLED) {
        MacroTable::from_entries(&config.macros, auto_cap)
    } else {
        MacroTable::empty(auto_cap)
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
            flags: SessionFlags::STD.difference(SessionFlags::SPELL_CHECK_ENABLED),
            ..Config::default()
        };
        let actions_off = type_keys(&mut session_with(cfg), "tools");
        assert_eq!(preedit_of(&actions_off), Some("tôls"));
    }

    #[test]
    fn dictionary_decides_at_commit_when_enabled() {
        let cfg = Config {
            flags: SessionFlags::STD | SessionFlags::SPELL_CHECK_WITH_DICTS,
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
            flags: SessionFlags::STD | SessionFlags::SPELL_CHECK_WITH_DICTS,
            ..Config::default()
        });
        type_keys(&mut s, "vieejt");
        let (_, actions) = s.process_key(KeyEvent::press(SPACE));
        assert!(commits(&actions, "việt "));
    }

    #[test]
    fn empty_dictionary_falls_back_to_rules_even_when_rules_are_off() {
        let mut flags = SessionFlags::STD | SessionFlags::SPELL_CHECK_WITH_DICTS;
        flags.remove(SessionFlags::SPELL_CHECK_WITH_RULES);
        let mut s = session_with(Config {
            flags,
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
    fn macro_expands_on_word_break() {
        let cfg = Config {
            flags: (SessionFlags::STD | SessionFlags::MACRO_ENABLED)
                .difference(SessionFlags::AUTO_CAPITALIZE_MACRO),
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
            flags: SessionFlags::STD | SessionFlags::MACRO_ENABLED, // STD has AUTO_CAPITALIZE_MACRO
            ..Config::default()
        };
        let mut s = session_with(cfg);
        s.macros = MacroTable::from_pairs(&[("vn", "Vietnam")], true);
        assert_eq!(s.macros.expand("vn").as_deref(), Some("vietnam")); // all-lower key → lower
        assert_eq!(s.macros.expand("VN").as_deref(), Some("VIETNAM")); // all-upper key → upper
        assert_eq!(s.macros.expand("Vn").as_deref(), Some("Vietnam")); // mixed → unchanged
    }

    #[test]
    fn set_config_switches_input_method_and_macros() {
        let mut s = session();
        let _ = s.set_config(Config {
            input_method: "VNI".to_string(),
            flags: SessionFlags::STD | SessionFlags::MACRO_ENABLED,
            macros: vec![("vn".to_string(), "Vietnam".to_string())],
            ..Config::default()
        });
        assert_eq!(s.config().input_method, "VNI");
        assert_eq!(s.macros.expand("vn").as_deref(), Some("vietnam"));
        let _ = s.set_config(Config {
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
    fn bracket_keys_type_a_letter_then_undo_to_a_literal() {
        let mut s = session_with(Config {
            input_method: "Telex 2".to_string(),
            ..Config::default()
        });
        // `[` types ơ; typed again it becomes a literal bracket and ends the word.
        assert_eq!(preedit_of(&type_keys(&mut s, "t[")), Some("tơ"));
        assert!(commits(&type_keys(&mut s, "["), "t["));
        // Where the letter cannot follow, the key stays literal.
        assert!(commits(&type_keys(&mut s, "f]"), "f]"));
    }

    #[test]
    fn unicode_keysyms_are_read_as_their_character() {
        let (handled, actions) = session().process_key(KeyEvent::press(0x0100_1ea1));
        assert!(handled);
        assert_eq!(preedit_of(&actions), Some("ạ"));
    }

    #[test]
    fn output_charset_is_applied_and_follows_set_config() {
        let mut s = session_with(Config {
            output_charset: "NCR Decimal".to_string(),
            ..Config::default()
        });
        assert_eq!(preedit_of(&type_keys(&mut s, "dd")), Some("&#273;"));
        // An unknown name falls back to Unicode.
        let _ = s.set_config(Config {
            output_charset: "No such charset".to_string(),
            ..Config::default()
        });
        assert_eq!(preedit_of(&type_keys(&mut s, "dd")), Some("đ"));
    }

    #[test]
    fn diff_suffix_deletes_then_adds() {
        assert_eq!(diff_suffix("a", "á"), (1, "á"));
        assert_eq!(diff_suffix("tiếng", "tiếng "), (0, " "));
        assert_eq!(diff_suffix("a", ""), (1, ""));
        assert_eq!(diff_suffix("abc", "abc"), (0, ""));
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
