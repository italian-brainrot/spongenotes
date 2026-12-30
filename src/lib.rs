//! SpongeNotes storage and Markdown APIs.
//!
//! The [`NoteStore`] type is independent of the desktop application. It can be
//! embedded in another Rust program to create, rename, read, and update notes.

mod crypto;
mod error;
pub mod markdown;
mod store;

#[cfg(feature = "gui")]
pub mod app;

pub use error::{Error, Result};
pub use store::{Note, NoteMetadata, NoteStore, Settings, validate_note_name};
