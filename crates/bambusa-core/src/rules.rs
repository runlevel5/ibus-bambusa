//! Transformation rules and their effect classification.

/// What a rule does to the composition it is applied to.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Effect {
    /// Append a character.
    #[default]
    Append,
    /// Put a diacritical mark on a character (`Mark::None` takes it off).
    Mark(Mark),
    /// Put a tone on a character (`Tone::None` takes it off).
    Tone(Tone),
}

impl Effect {
    pub fn is_append(self) -> bool {
        self == Effect::Append
    }

    pub fn is_mark(self) -> bool {
        matches!(self, Effect::Mark(_))
    }

    pub fn is_tone(self) -> bool {
        matches!(self, Effect::Tone(_))
    }
}

/// A diacritical mark.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Mark {
    #[default]
    None,
    Hat,
    Breve,
    Horn,
    Dash,
    Raw,
}

/// A tone marking.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Tone {
    #[default]
    None,
    Grave,
    Acute,
    Hook,
    Tilde,
    Dot,
}

impl Mark {
    /// The marks in the order the per-character mark families list them.
    pub(crate) const FAMILY_ORDER: [Mark; 5] =
        [Mark::None, Mark::Hat, Mark::Breve, Mark::Horn, Mark::Dash];
}

impl Tone {
    /// Every tone, in the order the vowel table lists a vowel's variants.
    pub(crate) const ALL: [Tone; 6] = [
        Tone::None,
        Tone::Grave,
        Tone::Acute,
        Tone::Hook,
        Tone::Tilde,
        Tone::Dot,
    ];
}

/// A single transformation rule keyed on an input character.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Rule {
    pub key: char,
    pub effect: Effect,
    pub effect_on: char,
    pub result: char,
    pub appended_rules: Vec<Rule>,
}

impl Rule {
    /// The tone this rule sets; `Tone::None` if it is not a tone rule.
    pub fn tone(&self) -> Tone {
        match self.effect {
            Effect::Tone(tone) => tone,
            _ => Tone::None,
        }
    }

    /// The mark this rule sets; `Mark::None` if it is not a mark rule.
    pub fn mark(&self) -> Mark {
        match self.effect {
            Effect::Mark(mark) => mark,
            _ => Mark::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rule_effect_accessors() {
        let tone = Rule {
            effect: Effect::Tone(Tone::Acute),
            ..Default::default()
        };
        assert_eq!((tone.tone(), tone.mark()), (Tone::Acute, Mark::None));
        assert!(tone.effect.is_tone() && !tone.effect.is_mark());

        let mark = Rule {
            effect: Effect::Mark(Mark::Horn),
            ..Default::default()
        };
        assert_eq!((mark.tone(), mark.mark()), (Tone::None, Mark::Horn));
        assert!(Rule::default().effect.is_append());
    }
}
