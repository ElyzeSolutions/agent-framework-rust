//! AG-UI for Agent Framework: an agent for a user interface, and the client of such an agent.
//!
//! AG-UI is a protocol of events. A screen sends the conversation, and gets text, calls of tools, state and questions
//! while the agent works.
//!
//! - [`Event`] and [`RunInput`]: the types of the protocol.
//! - [`messages_from_json`] and [`messages_to_json`]: messages of the protocol and of the framework.
//! - [`state_update`]: the answer of a tool that changes the state on the screen.

mod ids;
mod json;
mod messages;
mod protocol;
mod state;
mod tools;

pub use json::read_object;
pub use messages::{
    HOST_PAYLOAD, HOST_PAYLOAD_OMITTED, MAX_HOST_HISTORY_BYTES, MCP_HOST_PAYLOAD, MCP_RESULT,
    MODEL_CONTENT, Sourced, clean_messages, host_history, host_payload_size, messages_from_json,
    messages_to_host_history, messages_to_json, messages_to_snapshot, protocol_role, read_content,
    read_medium, read_messages, remove_duplicates, repair_history, screen_form, text_of_contents,
};
pub use protocol::{Event, EventKind, Interrupt, Outcome, ResumeEntry, ResumeStatus, RunInput};
pub use state::{
    STATE_CARRIER, StateUpdate, TOOL_RESULT_DISPLAY, TOOL_RESULT_STATE, merge_state, state_carrier,
    state_of_arguments, state_update,
};
pub use tools::{run_tools, tools_from_json, tools_to_json};
