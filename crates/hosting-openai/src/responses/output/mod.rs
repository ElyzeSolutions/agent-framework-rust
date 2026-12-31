//! The contents of a run as output items, and the events that tell how the items grow.
//!
//! One machine makes both, so an item has the same id and the same place in the events and in the finished answer.

mod calls;
mod hosted;
mod message;
mod parts;
#[cfg(feature = "workflows")]
mod steps;
mod writer;

#[cfg(feature = "workflows")]
pub use steps::StepRule;
pub(super) use writer::Writer;

/// What to do with a picture or a file that stands alone in an answer. The API has no output item for it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum MediaRule {
    /// The answer fails.
    #[default]
    Refuse,
    /// It becomes a part of a message, in the form that the API has for the input: `input_image`, `input_audio` or `input_file`.
    /// The official clients read such a part, but their types do not name it.
    Show,
}
