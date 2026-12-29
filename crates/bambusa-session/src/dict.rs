//! Vietnamese word dictionary for spell-check (`SPELL_CHECK_WITH_DICTS`).
//!
//! The frontend says where the word list lives; it is loaded lazily on first
//! lookup (so the cost is only paid when dictionary checking is actually
//! enabled). A missing file yields an empty set, in which case dictionary
//! checks simply never match.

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

    fn load(&self) -> HashSet<String> {
        self.path
            .as_ref()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .map(|s| {
                s.lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_and_missing_files_never_match() {
        assert!(!Dictionary::empty().contains("việt"));
        assert!(!Dictionary::from_path("/nonexistent/bambusa.dict").contains("việt"));
    }

    #[test]
    fn from_words_matches_exactly() {
        let d = Dictionary::from_words(["việt"]);
        assert!(d.contains("việt"));
        assert!(!d.contains("viet"));
    }
}
