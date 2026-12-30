//! Vietnamese word dictionary for spell-check (`SPELL_CHECK_WITH_DICTS`).
//!
//! The frontend says where the word list lives; it is loaded lazily on first
//! lookup (so the cost is only paid when dictionary checking is actually
//! enabled). A missing file yields an empty set, which a session treats as
//! having no dictionary at all rather than rejecting every word.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::OnceLock;

/// A set of known lowercase Vietnamese words, one per line in its source file.
#[derive(Debug, Default)]
pub struct Dictionary {
    path: Option<PathBuf>,
    words: OnceLock<HashSet<String>>,
}

impl Dictionary {
    /// A dictionary with no words: every lookup misses.
    pub fn empty() -> Self {
        Self::default()
    }

    /// A dictionary read from `path` on first lookup.
    pub fn from_path(path: impl Into<PathBuf>) -> Self {
        Self {
            path: Some(path.into()),
            words: OnceLock::new(),
        }
    }

    /// A dictionary holding exactly `words`.
    pub fn from_words<I, S>(words: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            path: None,
            words: OnceLock::from(words.into_iter().map(Into::into).collect::<HashSet<_>>()),
        }
    }

    /// Whether `word` (lowercase composed Vietnamese) is a known dictionary word.
    pub fn contains(&self, word: &str) -> bool {
        self.words.get_or_init(|| self.load()).contains(word)
    }

    /// Whether there are no words at all (nothing was given, or the file
    /// could not be read).
    pub fn is_empty(&self) -> bool {
        self.words.get_or_init(|| self.load()).is_empty()
    }

    fn load(&self) -> HashSet<String> {
        let Some(path) = &self.path else {
            return HashSet::new();
        };
        match std::fs::read_to_string(path) {
            Ok(text) => text
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(str::to_string)
                .collect(),
            Err(err) => {
                eprintln!("bambusa: cannot read dictionary {}: {err}", path.display());
                HashSet::new()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_and_missing_files_never_match() {
        assert!(!Dictionary::empty().contains("việt"));
        assert!(Dictionary::empty().is_empty());
        let missing = Dictionary::from_path("/nonexistent/bambusa.dict");
        assert!(!missing.contains("việt"));
        assert!(missing.is_empty());
    }

    #[test]
    fn from_words_matches_exactly() {
        let d = Dictionary::from_words(["việt"]);
        assert!(d.contains("việt"));
        assert!(!d.contains("viet"));
        assert!(!d.is_empty());
    }
}
