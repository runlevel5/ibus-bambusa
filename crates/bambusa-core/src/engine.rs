//! The public composition engine: feed it keystrokes, read back Vietnamese.

use crate::flatten::flatten;
use crate::input_method::InputMethod;
use crate::mode::{EngineFlags, Mode};
use crate::transform::{
    IdGen, Retarget, Transformation, break_composition, extract_last_syllable, extract_last_word,
    extract_last_word_with_punctuation_marks, find_target, generate_fallback_transformations,
    generate_transformations, is_valid as composition_is_valid, matches_uoh_tail,
    new_appending_trans, refresh_last_tone_target,
};
use crate::unicode_tables::{can_process_key, to_lower};

/// Composes Vietnamese text from a stream of keystrokes for one input method.
#[derive(Debug)]
pub struct BambusaEngine {
    composition: Vec<Transformation>,
    input_method: InputMethod,
    flags: EngineFlags,
    ids: IdGen,
}

impl BambusaEngine {
    pub fn new(input_method: InputMethod, flags: EngineFlags) -> Self {
        Self {
            composition: Vec::new(),
            input_method,
            flags,
            ids: IdGen::new(),
        }
    }

    pub fn input_method(&self) -> &InputMethod {
        &self.input_method
    }

    pub fn set_flags(&mut self, flags: EngineFlags) {
        self.flags = flags;
    }

    pub fn flags(&self) -> EngineFlags {
        self.flags
    }

    /// Whether the last word could still become a valid Vietnamese syllable.
    pub fn is_valid_so_far(&self) -> bool {
        self.last_word_is_valid(false)
    }

    /// Whether the last word is a valid Vietnamese syllable as it stands.
    pub fn is_valid_word(&self) -> bool {
        self.last_word_is_valid(true)
    }

    fn last_word_is_valid(&self, complete: bool) -> bool {
        let split = extract_last_word(&self.composition, &self.input_method.keys);
        composition_is_valid(&self.composition[split..], complete)
    }

    /// The last word, rendered under `mode`.
    pub fn last_word(&self, mode: Mode) -> String {
        let split = extract_last_word(&self.composition, &self.input_method.keys);
        flatten(&self.composition[split..], mode)
    }

    /// Everything since the last space, rendered under `mode`: the last word
    /// together with any punctuation typed around it.
    pub fn last_word_with_punctuation(&self, mode: Mode) -> String {
        let split = extract_last_word_with_punctuation_marks(&self.composition);
        flatten(&self.composition[split..], mode)
    }

    /// Everything typed since the last reset, rendered under `mode`.
    pub fn full_text(&self, mode: Mode) -> String {
        flatten(&self.composition, mode)
    }

    pub fn can_process_key(&self, key: char) -> bool {
        can_process_key(key, &self.input_method.keys)
    }

    pub fn reset(&mut self) {
        self.composition.clear();
    }

    pub fn process_string(&mut self, input: &str, mode: Mode) {
        for key in input.chars() {
            self.process_key(key, mode);
        }
    }

    pub fn process_key(&mut self, key: char, mode: Mode) {
        let lower = to_lower(key);
        let is_upper = key.is_uppercase();
        if mode.contains(Mode::ENGLISH) || !self.can_process_key(lower) {
            let trans = new_appending_trans(&mut self.ids, lower, is_upper);
            self.composition.push(trans);
            return;
        }
        let comp = std::mem::take(&mut self.composition);
        self.composition = self.new_composition(comp, lower, is_upper);
    }

    /// Restore the last word to its raw keystrokes, dropping every mark and
    /// tone composed onto it.
    pub fn restore_last_word(&mut self) {
        let split = extract_last_word(&self.composition, &self.input_method.keys);
        let last_word = self.composition.split_off(split);
        let raw = break_composition(&mut self.ids, &last_word);
        self.composition.extend(raw);
    }

    /// Remove the last character and the effects attached to it, then move
    /// the tone to where it belongs in what is left.
    pub fn remove_last_char(&mut self) {
        self.remove_last(true);
    }

    /// Remove the last character and the effects attached to it, leaving the
    /// tone where it is.
    pub fn pop_last_char(&mut self) {
        self.remove_last(false);
    }

    fn remove_last(&mut self, refresh_tone: bool) {
        let Some(last) = self
            .composition
            .iter()
            .rev()
            .find(|t| t.rule.effect.is_append())
        else {
            return;
        };
        let (last_id, last_key) = (last.id, last.rule.key);
        if !self.can_process_key(last_key) {
            self.composition.pop();
            return;
        }
        let split = extract_last_word(&self.composition, &self.input_method.keys);
        let mut word = self.composition.split_off(split);
        word.retain(|t| t.id != last_id && t.target != Some(last_id));
        if refresh_tone {
            let (extra, retarget) = self.refresh_tone(&word);
            word.extend(extra);
            apply_retarget(&mut word, retarget);
        }
        self.composition.append(&mut word);
    }

    fn new_composition(
        &mut self,
        mut composition: Vec<Transformation>,
        key: char,
        is_upper: bool,
    ) -> Vec<Transformation> {
        // The prefix before the last syllable is unchanged, so mutate in place:
        // generate from the last-syllable slice, then append what it produced.
        let split = extract_last_syllable(&composition);
        let (generated, retarget) = self.generate(&composition[split..], key, is_upper);
        composition.extend(generated);
        apply_retarget(&mut composition, retarget);
        composition
    }

    /// Generate the transformations a keypress adds: try rule-based generation,
    /// fall back to a plain append plus the uow shortcut, then reposition the
    /// last tone. Returns the new transformations plus a deferred retarget.
    fn generate(
        &mut self,
        composition: &[Transformation],
        key: char,
        is_upper: bool,
    ) -> (Vec<Transformation>, Option<Retarget>) {
        let rules = self.input_method.rules_for_key(to_lower(key));
        let mut transformations =
            generate_transformations(&mut self.ids, composition, rules, self.flags, key, is_upper);
        // Build the `composition + transformations` view once and reuse it for
        // both the uow shortcut probe and the tone refresh. Reserve up front so
        // appending the generated transformations never reallocates (a fallback
        // yields a handful, plus at most one virtual uow transformation).
        let mut combined = Vec::with_capacity(composition.len() + transformations.len().max(2) + 1);
        combined.extend_from_slice(composition);
        if transformations.is_empty() {
            transformations =
                generate_fallback_transformations(&mut self.ids, rules, key, is_upper);
            combined.extend(transformations.iter().cloned());
            if let Some(virtual_trans) = self.apply_uow_shortcut(&combined) {
                transformations.push(virtual_trans.clone());
                combined.push(virtual_trans);
            }
        } else {
            combined.extend(transformations.iter().cloned());
        }
        let (refresh, retarget) = self.refresh_tone(&combined);
        transformations.extend(refresh);
        (transformations, retarget)
    }

    /// The `uow` typing shortcut: a virtual horn rule targeting `u`/`o`.
    fn apply_uow_shortcut(&mut self, composition: &[Transformation]) -> Option<Transformation> {
        let super_key = *self.input_method.super_keys.first()?;
        let str = flatten(composition, Mode::TONELESS | Mode::LOWERCASE);
        if !matches_uoh_tail(&str) {
            return None;
        }
        let rules = self.input_method.rules_for_key(to_lower(super_key));
        let (target_id, mut missing_rule) = find_target(composition, rules, self.flags)?;
        missing_rule.key = '\0';
        Some(Transformation {
            id: self.ids.next_id(),
            rule: missing_rule,
            target: Some(target_id),
            is_upper_case: false,
        })
    }

    /// Reposition the most recent tone, but only under free tone marking and
    /// when the syllable is already valid.
    fn refresh_tone(
        &mut self,
        composition: &[Transformation],
    ) -> (Vec<Transformation>, Option<Retarget>) {
        if self.flags.contains(EngineFlags::FREE_TONE_MARKING)
            && composition_is_valid(composition, false)
        {
            refresh_last_tone_target(
                &mut self.ids,
                composition,
                self.flags.contains(EngineFlags::STD_TONE_STYLE),
            )
        } else {
            (Vec::new(), None)
        }
    }
}

fn apply_retarget(composition: &mut [Transformation], retarget: Option<Retarget>) {
    if let Some((id, new_target)) = retarget {
        for trans in composition.iter_mut() {
            if trans.id == id {
                trans.target = new_target;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input_method::parse_input_method;

    fn engine(im: &str) -> BambusaEngine {
        BambusaEngine::new(parse_input_method(im).unwrap(), EngineFlags::STD)
    }

    fn typed(im: &str, keys: &str) -> String {
        let mut e = engine(im);
        e.process_string(keys, Mode::VIETNAMESE);
        e.last_word(Mode::VIETNAMESE)
    }

    #[test]
    fn telex_words() {
        assert_eq!(typed("Telex", "tieesng"), "tiếng");
        assert_eq!(typed("Telex", "Vieejt"), "Việt");
        assert_eq!(typed("Telex", "nguoiwf"), "người");
        assert_eq!(typed("Telex", "chuyeenr"), "chuyển");
    }

    #[test]
    fn vni_and_viqr() {
        assert_eq!(typed("VNI", "tie61ng"), "tiếng");
        assert_eq!(typed("VIQR", "tie^'ng"), "tiếng");
    }

    #[test]
    fn remove_last_char_undoes_effects() {
        let mut e = engine("Telex");
        e.process_string("vieejt", Mode::VIETNAMESE);
        assert_eq!(e.last_word(Mode::VIETNAMESE), "việt");
        e.remove_last_char();
        assert_eq!(e.last_word(Mode::VIETNAMESE), "việ");
    }

    #[test]
    fn restore_last_word_to_raw() {
        let mut e = engine("Telex");
        e.process_string("dddd", Mode::VIETNAMESE);
        e.restore_last_word();
        assert_eq!(e.full_text(Mode::ENGLISH), "dddd");
    }

    #[test]
    fn english_mode_passes_through() {
        let mut e = engine("Telex");
        e.process_string("xin chao", Mode::ENGLISH);
        assert_eq!(e.full_text(Mode::VIETNAMESE), "xin chao");
    }
}
