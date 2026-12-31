//! The messages of a conversation: where they are kept, and which ones.

mod approvals;
mod deferred;
mod file;
mod in_session;
mod lines;
mod overlap;
mod stored_calls;

pub(crate) use deferred::without_deferred_results;
pub(crate) use stored_calls::{Stored, call_ids};

pub use approvals::remove_finished_approvals;
pub use file::FileHistory;
pub use in_session::SessionHistory;
pub use overlap::new_messages;

use agent_framework_core::types::Message;
use serde_json::Value;

/// Compaction sets this mark on a message that the model does not see any more.
fn is_excluded(message: &Message) -> bool {
    message.additional_properties.get("_excluded") == Some(&Value::Bool(true))
}
