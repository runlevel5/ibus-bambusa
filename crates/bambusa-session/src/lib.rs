//! A Vietnamese typing session, independent of any desktop or input-method
//! framework.
//!
//! `bambusa-core` turns keystrokes into a composed syllable; this crate adds
//! the behaviour that makes that an input method: when to show preedit, when
//! to commit, how backspace and word breaks behave, macro expansion, and
//! restoring non-Vietnamese words.
//!
//! A frontend (IBus, a Wayland input-method client, …) feeds [`KeyEvent`]s to
//! a [`Session`] and carries out the [`Action`]s it returns. The session does
//! no I/O of its own: settings arrive as a plain [`Config`], and the optional
//! word list as a [`Dictionary`] the frontend points at a file.

mod action;
mod config;
mod dict;
mod flags;
mod key;
mod macros;
mod session;

pub use action::Action;
pub use config::Config;
pub use dict::Dictionary;
pub use flags::{InputMode, SessionFlags};
pub use key::{KeyEvent, Modifiers, keysyms};
pub use session::Session;
