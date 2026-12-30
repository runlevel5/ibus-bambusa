//! Turns a session's actions into what one input-method `commit` carries.
//!
//! The protocol applies a commit as: delete surrounding text, insert the
//! commit string, show the preedit. It forgets the preedit after every commit,
//! and counts deletions in bytes, where the session counts characters.

use bambusa_session::Action;

/// How much committed text to remember, in bytes. A session only deletes text
/// from the word it is composing, so this is far more than it can ask for.
const TAIL_LIMIT: usize = 256;

/// The state for one `commit` request.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Batch {
    /// Bytes to delete before the cursor.
    pub delete_before: u32,
    /// Text to insert at the cursor.
    pub commit: String,
    /// The preedit to show after the commit; empty for none.
    pub preedit: String,
}

/// Tracks what the client shows so that actions can be turned into batches.
#[derive(Debug, Default)]
pub struct Output {
    /// The preedit currently shown.
    preedit: String,
    /// The text most recently committed, which is what a deletion removes.
    tail: String,
}

impl Output {
    /// Forget what the client shows: the text field changed.
    pub fn clear(&mut self) {
        self.preedit.clear();
        self.tail.clear();
    }

    /// The batch that carries out `actions`, or `None` if they change nothing.
    pub fn apply(&mut self, actions: Vec<Action>) -> Option<Batch> {
        let shown = self.preedit.clone();
        let mut delete_before = 0;
        let mut commit = String::new();
        for action in actions {
            match action {
                Action::CommitText(text) => commit.push_str(&text),
                Action::UpdatePreedit { text, .. } => self.preedit = text,
                Action::HidePreedit => self.preedit.clear(),
                Action::DeleteSurroundingText { nchars, .. } => {
                    // Text committed earlier in this batch never reaches the
                    // client; the rest comes off what it already has.
                    let left = pop_chars(&mut commit, nchars as usize);
                    let before = self.tail.len();
                    if pop_chars(&mut self.tail, left) > 0 {
                        eprintln!("cosmic-bambusa: asked to delete text it did not commit");
                    }
                    delete_before += (before - self.tail.len()) as u32;
                }
            }
        }
        if delete_before == 0 && commit.is_empty() && self.preedit == shown {
            return None;
        }
        self.remember(&commit);
        Some(Batch {
            delete_before,
            commit,
            preedit: self.preedit.clone(),
        })
    }

    fn remember(&mut self, committed: &str) {
        self.tail.push_str(committed);
        if self.tail.len() > TAIL_LIMIT {
            let mut cut = self.tail.len() - TAIL_LIMIT;
            while !self.tail.is_char_boundary(cut) {
                cut += 1;
            }
            self.tail.drain(..cut);
        }
    }
}

/// Remove up to `n` characters from the end of `text`; returns how many of the
/// `n` it did not have.
fn pop_chars(text: &mut String, n: usize) -> usize {
    for done in 0..n {
        if text.pop().is_none() {
            return n - done;
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(text: &str) -> Action {
        Action::CommitText(text.to_string())
    }

    fn preedit(text: &str) -> Action {
        Action::UpdatePreedit {
            text: text.to_string(),
            underline: true,
        }
    }

    fn delete(nchars: u32) -> Action {
        Action::DeleteSurroundingText {
            offset: -(nchars as i32),
            nchars,
        }
    }

    #[test]
    fn preedit_is_repeated_until_hidden() {
        let mut out = Output::default();
        let batch = out.apply(vec![preedit("việ")]).unwrap();
        assert_eq!(batch.preedit, "việ");
        assert_eq!(out.apply(vec![preedit("việ")]), None);

        // A commit that says nothing about the preedit must still carry it.
        assert_eq!(out.apply(vec![commit("x")]).unwrap().preedit, "việ");

        let batch = out
            .apply(vec![commit("việt "), Action::HidePreedit])
            .unwrap();
        assert_eq!(
            (batch.commit.as_str(), batch.preedit.as_str()),
            ("việt ", "")
        );
        assert_eq!(out.apply(vec![Action::HidePreedit]), None);
    }

    #[test]
    fn deletions_are_counted_in_bytes() {
        let mut out = Output::default();
        out.apply(vec![commit("vie")]).unwrap();
        // "vie" becomes "viê": one character goes, one comes.
        let batch = out.apply(vec![delete(1), commit("ê")]).unwrap();
        assert_eq!((batch.delete_before, batch.commit.as_str()), (1, "ê"));
        // "viê" becomes "việ": "ê" is two bytes.
        let batch = out.apply(vec![delete(1), commit("ệ")]).unwrap();
        assert_eq!((batch.delete_before, batch.commit.as_str()), (2, "ệ"));
        // Two characters: "i" and "ệ".
        assert_eq!(out.apply(vec![delete(2)]).unwrap().delete_before, 4);
    }

    #[test]
    fn deleting_text_from_the_same_batch_sends_nothing() {
        let mut out = Output::default();
        out.apply(vec![commit("a")]).unwrap();
        let batch = out
            .apply(vec![commit("bc"), delete(3), commit("d")])
            .unwrap();
        assert_eq!((batch.delete_before, batch.commit.as_str()), (1, "d"));
    }

    #[test]
    fn unknown_text_is_left_alone() {
        let mut out = Output::default();
        out.apply(vec![commit("a")]).unwrap();
        out.clear();
        assert_eq!(out.apply(vec![delete(1)]), None);
    }

    #[test]
    fn remembered_text_is_bounded() {
        let mut out = Output::default();
        for _ in 0..200 {
            out.apply(vec![commit("ệ")]).unwrap();
        }
        assert!(out.tail.len() <= TAIL_LIMIT);
        assert!(out.tail.chars().all(|c| c == 'ệ'));
    }
}
