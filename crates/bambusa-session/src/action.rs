//! What a session asks its frontend to do.

/// One step for the frontend to carry out, in the order returned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Commit finalized text to the client.
    CommitText(String),
    /// Show/replace the in-progress preedit text.
    UpdatePreedit {
        text: String,
        /// Cursor position within `text`, in characters.
        cursor_pos: u32,
        visible: bool,
        /// Whether to draw the single underline beneath the preedit.
        underline: bool,
    },
    /// Hide the preedit text.
    HidePreedit,
    /// Delete `nchars` characters starting `offset` characters from the cursor
    /// (negative is before it), via the client's surrounding-text support.
    DeleteSurroundingText { offset: i32, nchars: u32 },
}
