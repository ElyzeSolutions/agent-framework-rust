//! The names that the scheduler knows.
//!
//! A run continues after a restart only when each name still leads to the same code. So all names are made here, and a name that
//! can change with a restart is refused.

mod address;
mod child;
mod workflow;

pub use address::{AddressVersion, AgentSessionId, PREFIX};
pub(crate) use child::is_event_name;
pub use child::{
    REQUEST_SEPARATOR, RequestHop, answer_event_name, child_instance_id, public_request_id,
    qualify_request_id, split_request_id,
};
pub use workflow::{
    MAX_EXECUTOR_ID, WORKFLOW_INPUT, activity_name, check_executor_id, check_instance_id,
    check_workflow_name, is_generated_name, message_id, orchestration_name, parse_message_id,
    scoped_executor_id, workflow_name,
};
