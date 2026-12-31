//! Messages of the protocol and messages of the framework.
//!
//! A message of the protocol stays a JSON object. It comes from a stranger, and a stored message must keep the fields
//! that this version does not know.

mod approval_payload;
mod content;
mod duplicates;
mod history;
mod host_payload;
mod inbound;
mod media;
mod outbound;
mod role;
mod snapshot_form;
mod sourced;
mod split;

pub use content::read_content;
pub use duplicates::remove_duplicates;
pub use history::repair_history;
pub use host_payload::{
    HOST_PAYLOAD, HOST_PAYLOAD_OMITTED, MAX_HOST_HISTORY_BYTES, MCP_HOST_PAYLOAD, MCP_RESULT,
    MODEL_CONTENT, host_payload_size, screen_form,
};
pub use inbound::{messages_from_json, read_messages};
pub use media::read_medium;
pub use outbound::{
    clean_messages, host_history, messages_to_host_history, messages_to_json, text_of_contents,
};
pub(crate) use role::leave_out_instructions;
pub use role::protocol_role;
pub use snapshot_form::messages_to_snapshot;
pub use sourced::Sourced;

pub(crate) use approval_payload::CONFIRM;
pub(crate) use host_payload::{host_fields, host_payload, model_items, stored_form, within_limit};
pub(crate) use media::replace_old_media;
pub(crate) use snapshot_form::{rename, to_snapshot};
