//! Between the messages of the framework and the ones of the protocol.

mod data_uri;
mod metadata;
mod outgoing;
mod parts;
mod state;

pub use data_uri::base64_of;
pub use metadata::A2A_METADATA;
pub(crate) use metadata::{joined, properties};
pub use outgoing::message_to_a2a;
pub use parts::{contents_from_parts, parts_from_contents, role_of};
pub use state::{A2ASession, TaskToken};
