//! What a request says, as values of the framework.
//!
//! The screen sends the form of the Responses API of `OpenAI`. An unknown part is left out, but a message without any known part is an
//! error: an agent never gets an empty message that nobody wrote.

mod answers;
mod approvals;
mod media;
mod messages;
mod part;
mod workflow;

pub use answers::{fit_answer, read_answers};
pub use approvals::Approvals;
pub use media::infer_media_type;
pub(crate) use media::path_of;
pub use messages::{is_message_list, read_input, read_messages};
pub use part::read_part;
pub use workflow::{read_typed, read_workflow_input};
