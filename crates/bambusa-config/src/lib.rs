//! Shared engine configuration, backed by GSettings (dconf).
//!
//! Lives in its own crate so the engine binary and the preferences GUI read and
//! write exactly the same settings through one schema, with no risk of drift.

pub mod config;

pub use bambusa_session::InputMode;
pub use config::{SCHEMA_ID, format_macro, keys, load, parse_macro, read_macros, write_macros};
