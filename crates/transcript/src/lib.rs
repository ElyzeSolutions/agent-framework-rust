//! The messages of one run, and what the framework knows about them.
//!
//! A run has one [`Transcript`]. Each model call gets a [`MessageList`] of it: middleware and compaction change this list, and never
//! the messages of the run. Only decisions of compaction go back, through [`Transcript::apply`].
//!
//! Nothing here is async, and nothing here knows a model, a tool or a session.

mod call_ids;
mod entry;
mod list;
mod marks;
mod tokens;
mod transcript;

pub use call_ids::unique_call_ids;
pub use entry::{Entry, MessageKey, Origin};
pub use list::{Change, MessageList};
pub use marks::{GroupKind, GroupMark, Marks};
pub use tokens::{CharacterEstimate, Tokenizer};
pub use transcript::Transcript;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
