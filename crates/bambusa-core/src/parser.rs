//! Parsing of the input-method rule DSL into [`Rule`] lists.

use std::collections::HashMap;
use std::sync::LazyLock;

use crate::rules::{Effect, Mark, Rule, Tone};
use crate::unicode_tables::{add_tone_to_char, find_mark_from_char, get_mark_family, is_vowel};

/// Named tone effects recognised in a definition line.
static TONES: LazyLock<HashMap<&'static str, Tone>> = LazyLock::new(|| {
    HashMap::from([
        ("XoáDấuThanh", Tone::None),
        ("DấuSắc", Tone::Acute),
        ("DấuHuyền", Tone::Grave),
        ("DấuNgã", Tone::Tilde),
        ("DấuNặng", Tone::Dot),
        ("DấuHỏi", Tone::Hook),
    ])
});

/// A mark clause: `effective-chars _ result-chars [appended]`, e.g.
/// `uoa_ươă__ư` (on `u`, `o`, `a` give `ư`, `ơ`, `ă`; otherwise append `ư`).
struct MarkClause<'a> {
    effective_on: &'a str,
    results: &'a str,
    appended: &'a str,
}

/// The first mark clause in `line`: a run of ASCII letters, `_`, a run of
/// letters, then any trailing letters and underscores.
fn mark_clause(line: &str) -> Option<MarkClause<'_>> {
    let mut run_start = None;
    for (i, c) in line.char_indices() {
        if c.is_ascii_alphabetic() {
            run_start.get_or_insert(i);
            continue;
        }
        let Some(start) = run_start.take() else {
            continue;
        };
        if c != '_' {
            continue;
        }
        let after = &line[i + 1..];
        let results_len = prefix_len(after, char::is_alphabetic);
        if results_len == 0 {
            continue;
        }
        let tail = &after[results_len..];
        let appended_len = prefix_len(tail, |c| c == '_' || c.is_alphabetic());
        return Some(MarkClause {
            effective_on: &line[start..i],
            results: &after[..results_len],
            appended: &tail[..appended_len],
        });
    }
    None
}

/// The letters of a bare appending clause such as `_ă` or `__ư`: the first run
/// of letters that follows an underscore.
fn appended_letters(value: &str) -> Option<&str> {
    value.match_indices('_').find_map(|(i, _)| {
        let after = &value[i + 1..];
        let len = prefix_len(after, char::is_alphabetic);
        (len > 0).then(|| &after[..len])
    })
}

/// The byte length of the longest prefix of `s` whose characters all satisfy
/// `pred`.
fn prefix_len(s: &str, pred: impl Fn(char) -> bool) -> usize {
    s.find(|c| !pred(c)).unwrap_or(s.len())
}

/// Parse one definition line keyed on `key` into its rules.
pub(crate) fn parse_rules(key: char, line: &str) -> Vec<Rule> {
    if let Some(&tone) = TONES.get(line) {
        vec![Rule {
            key,
            effect: Effect::Tone(tone),
            ..Default::default()
        }]
    } else {
        parse_toneless_rules(key, line)
    }
}

fn parse_toneless_rules(key: char, line: &str) -> Vec<Rule> {
    let mut rules = Vec::new();
    let lower = line.to_lowercase();
    if let Some(clause) = mark_clause(&lower) {
        for (effective_on, result) in clause.effective_on.chars().zip(clause.results.chars()) {
            let Some(effect) = find_mark_from_char(result) else {
                continue;
            };
            rules.extend(parse_toneless_rule(key, effective_on, result, effect));
        }
        if let Some(rule) = get_appending_rule(key, clause.appended) {
            rules.push(rule);
        }
    } else if let Some(rule) = get_appending_rule(key, line) {
        rules.push(rule);
    }
    rules
}

fn parse_toneless_rule(key: char, effective_on: char, result: char, effect: Mark) -> Vec<Rule> {
    let mut rules = Vec::new();
    for chr in get_mark_family(effective_on) {
        if chr == result {
            // Re-pressing the key toggles the mark back off.
            rules.push(Rule {
                key,
                effect: Effect::Mark(Mark::None),
                effect_on: result,
                result: effective_on,
                ..Default::default()
            });
        } else if is_vowel(chr) {
            // The mark must survive every tone, so emit one rule per tone.
            for tone in Tone::ALL {
                rules.push(Rule {
                    key,
                    effect: Effect::Mark(effect),
                    effect_on: add_tone_to_char(chr, tone),
                    result: add_tone_to_char(result, tone),
                    ..Default::default()
                });
            }
        } else {
            rules.push(Rule {
                key,
                effect: Effect::Mark(effect),
                effect_on: chr,
                result,
                ..Default::default()
            });
        }
    }
    rules
}

fn get_appending_rule(key: char, value: &str) -> Option<Rule> {
    let appending = |chr| Rule {
        key,
        effect_on: chr,
        result: chr,
        ..Default::default()
    };
    let mut letters = appended_letters(value)?.chars();
    let mut rule = appending(letters.next()?);
    rule.appended_rules.extend(letters.map(appending));
    Some(rule)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tone_line_yields_single_tone_rule() {
        let rules = parse_rules('s', "DấuSắc");
        assert_eq!(rules.len(), 1);
        assert!(rules[0].effect.is_tone());
        assert_eq!(rules[0].tone(), Tone::Acute);
        assert_eq!(rules[0].key, 's');
    }

    #[test]
    fn mark_line_maps_vowel_across_tones() {
        // Telex "a": A_Â -> 'a' adds hat, including a toggle-off rule.
        let rules = parse_rules('a', "A_Â");
        assert!(rules.iter().all(|r| r.effect.is_mark()));
        // a -> â among the generated mappings.
        assert!(
            rules
                .iter()
                .any(|r| r.effect_on == 'a' && r.result == 'â' && r.mark() == Mark::Hat)
        );
        // toggle: â -> a with no mark.
        assert!(rules.iter().any(|r| r.effect_on == 'â'
            && r.result == 'a'
            && r.effect == Effect::Mark(Mark::None)));
    }

    #[test]
    fn appending_clause_preserves_case() {
        // Microsoft "!": "_Ă" appends a capital Ă (else-branch keeps case).
        let rules = parse_rules('!', "_Ă");
        assert_eq!(rules.len(), 1);
        assert!(rules[0].effect.is_append());
        assert_eq!(rules[0].result, 'Ă');
        // "__ă" stays lowercase.
        let lower = parse_rules('1', "__ă");
        assert_eq!(lower[0].result, 'ă');
    }

    #[test]
    fn trailing_append_clause_is_captured() {
        // Telex W "w": UOA_ƯƠĂ__Ư -> mark rules plus an appending 'ư'.
        let rules = parse_rules('w', "UOA_ƯƠĂ__Ư");
        assert!(
            rules
                .iter()
                .any(|r| r.effect.is_append() && r.result == 'ư')
        );
        assert!(
            rules
                .iter()
                .any(|r| r.effect_on == 'u' && r.result == 'ư' && r.mark() == Mark::Horn)
        );
    }

    #[test]
    fn tone_rules() {
        let rules = parse_rules('z', "XoáDấuThanh");
        assert_eq!(rules.len(), 1);
        assert!(rules[0].effect.is_tone());
        assert_eq!(rules[0].tone(), Tone::None);

        let rules = parse_rules('x', "DấuNgã");
        assert_eq!(rules.len(), 1);
        assert!(rules[0].effect.is_tone());
        assert_eq!(rules[0].tone(), Tone::Tilde);
    }

    #[test]
    fn toneless_dd_and_append() {
        let rules = parse_toneless_rules('d', "D_Đ");
        assert_eq!(rules.len(), 2);
        assert!(rules[0].effect.is_mark());
        assert_eq!(rules[0].mark(), Mark::Dash);
        assert_eq!(rules[0].effect_on, 'd');

        let rules = parse_toneless_rules('{', "_Ư");
        assert_eq!(rules.len(), 1);
        assert!(rules[0].effect.is_append());
        assert_eq!(rules[0].effect_on, 'Ư');
    }

    #[test]
    fn uoa_rule_layout() {
        let rules = parse_toneless_rules('w', "UOA_ƯƠĂ");
        assert_eq!(rules.len(), 33);
        assert_eq!(rules[0].mark(), Mark::Horn);
        assert_eq!(rules[0].effect_on, 'u');
        assert_eq!(rules[7].mark(), Mark::Horn);
        assert_eq!(rules[7].effect_on, 'o');
        assert_eq!(rules[20].mark(), Mark::Breve);
        assert_eq!(rules[20].effect_on, 'a');

        let rules = parse_toneless_rules('w', "UOA_ƯƠĂ__Ư");
        assert_eq!(rules.len(), 34);
        assert_eq!(rules[20].mark(), Mark::Breve);
        assert_eq!(rules[20].effect_on, 'a');
        assert!(rules[33].effect.is_append());
        assert_eq!(rules[33].effect_on, 'ư');
    }

    #[test]
    fn nested_appended_rules() {
        let rules = parse_toneless_rules('[', "__ươ");
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].appended_rules.len(), 1);
        assert!(rules[0].appended_rules[0].effect.is_append());
        assert_eq!(rules[0].appended_rules[0].effect_on, 'ơ');

        let rules = parse_toneless_rules('{', "__ƯƠ");
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].appended_rules.len(), 1);
        assert_eq!(rules[0].appended_rules[0].effect_on, 'Ơ');
    }
}
