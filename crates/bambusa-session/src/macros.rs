//! User-defined text macros: `shortcut -> expansion` pairs, expanded on a word
//! break or Tab. The pairs come from the session's `Config`.
//!
//! With auto-capitalize on, keys are matched case-insensitively and the
//! expansion follows the typed case.

use std::collections::HashMap;

pub struct MacroTable {
    auto_capitalize: bool,
    table: HashMap<String, String>,
}

impl MacroTable {
    /// An empty table (macros disabled).
    pub fn empty(auto_capitalize: bool) -> Self {
        Self {
            auto_capitalize,
            table: HashMap::new(),
        }
    }

    /// Build a table from `(shortcut, expansion)` pairs.
    pub fn from_entries(entries: &[(String, String)], auto_capitalize: bool) -> Self {
        let mut table = HashMap::new();
        for (key, value) in entries {
            if key.is_empty() || value.is_empty() {
                continue;
            }
            let key = if auto_capitalize {
                key.to_lowercase()
            } else {
                key.clone()
            };
            table.insert(key, value.clone());
        }
        Self {
            auto_capitalize,
            table,
        }
    }

    fn norm(&self, key: &str) -> String {
        if self.auto_capitalize {
            key.to_lowercase()
        } else {
            key.to_string()
        }
    }

    /// The expansion for the typed `key`, or `None` if it is not a macro.
    /// With auto-capitalize on, the expansion follows the case of what was
    /// typed: all lower-case gives lower-case, all upper-case gives upper-case,
    /// anything else leaves it as stored.
    pub fn expand(&self, key: &str) -> Option<String> {
        let value = self.table.get(self.norm(key).as_str())?;
        if !self.auto_capitalize {
            return Some(value.clone());
        }
        let mut letters = key.chars().filter(|c| c.is_alphabetic()).peekable();
        Some(if letters.peek().is_none() {
            value.clone()
        } else if letters.clone().all(char::is_lowercase) {
            value.to_lowercase()
        } else if letters.all(char::is_uppercase) {
            value.to_uppercase()
        } else {
            value.clone()
        })
    }

    /// Whether `key` is a macro key or the prefix of one (so we keep buffering).
    pub fn has_prefix(&self, key: &str) -> bool {
        let key = self.norm(key);
        self.table.keys().any(|k| k.starts_with(&key))
    }

    #[cfg(test)]
    pub fn from_pairs(pairs: &[(&str, &str)], auto_capitalize: bool) -> Self {
        let entries: Vec<(String, String)> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Self::from_entries(&entries, auto_capitalize)
    }
}
