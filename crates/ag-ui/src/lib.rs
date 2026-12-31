//! AG-UI for Agent Framework: an agent for a user interface, and the client of such an agent.
//!
//! AG-UI is a protocol of events. A screen sends the conversation, and gets text, calls of tools, state and questions
//! while the agent works.
//!
//! - [`AgUiAgent`]: runs an agent for one request and gives the events.
//! - [`Endpoint`]: the address of such an agent. The feature `axum` makes a route of it.
//! - [`AgUiChatClient`]: a server of AG-UI as the model of an agent.
//! - `AgUiWorkflow` with the feature `workflows`: the same for a workflow.
//! - [`Event`] and [`RunInput`]: the types of the protocol.
//! - [`messages_from_json`] and [`messages_to_json`]: messages of the protocol and of the framework.
//! - [`A2ui`]: surfaces with cards, forms and lists that a model designs for the screen.
//! - [`EventWriter`]: from the contents of an answer to events.
//! - [`state_update`]: the answer of a tool that changes the state on the screen.

mod a2ui;
mod approvals;
mod client;
mod emit;
mod endpoint;
mod ids;
mod json;
mod messages;
mod ownership;
mod predict;
mod protocol;
mod resume;
mod run;
mod snapshots;
mod state;
mod tools;
#[cfg(feature = "workflows")]
mod workflow;

pub use a2ui::{
    A2UI_SCHEMA_CONTEXT, A2ui, A2uiAgent, A2uiAttempt, A2uiContext, A2uiGuidelines, A2uiProblem,
    check_a2ui_components,
};
pub use approvals::{
    Approval, ApprovalDecision, ApprovalError, ApprovalId, ApprovalOutcome, ApprovalOwner,
    ApprovalStatus, ApprovalStore, ApprovalThread, Decided, NewApproval, Permit, QuestionState,
};
pub use client::{
    AgUiChatClient, AgUiChatClientBuilder, AgUiConnection, EventConverter, RawEvents, RunCall,
    join_updates, read_interrupts, read_resume,
};
pub use emit::{EventWriter, canonical_interrupt, run_finished};
pub use endpoint::{Caller, Endpoint, EndpointBuilder, EventSource, Frames, Refusal};
pub use json::read_object;
pub use messages::{
    HOST_PAYLOAD, HOST_PAYLOAD_OMITTED, MAX_HOST_HISTORY_BYTES, MCP_HOST_PAYLOAD, MCP_RESULT,
    MODEL_CONTENT, Sourced, clean_messages, host_history, host_payload_size, messages_from_json,
    messages_to_host_history, messages_to_json, messages_to_snapshot, protocol_role, read_content,
    read_medium, read_messages, remove_duplicates, repair_history, screen_form, text_of_contents,
};
pub use predict::{PredictState, Prediction};
pub use protocol::{Event, EventKind, Interrupt, Outcome, ResumeEntry, ResumeStatus, RunInput};
pub use resume::{ResumeAnswer, StrictAnswer, find_resume, read_answers, read_answers_strictly};
pub use run::{AgUiAgent, AgUiOptions, ConversationKeeper, EventStream, RequestFacts, RunFacts};
pub use snapshots::{
    MemorySnapshots, SnapshotBuilder, SnapshotStore, ThreadKey, ThreadSession, ThreadSnapshot,
    extend_history, session_id,
};
pub use state::{
    STATE_CARRIER, StateUpdate, TOOL_RESULT_DISPLAY, TOOL_RESULT_STATE, merge_state, state_carrier,
    state_of_arguments, state_update,
};
pub use tools::{run_tools, tools_from_json, tools_to_json};
#[cfg(feature = "workflows")]
pub use workflow::{
    AgUiWorkflow, WorkflowWriter, workflow_contents, workflow_interrupt, workflow_response,
};

// Crates of others, for their types in this interface. The README names the versions.
#[cfg(feature = "axum")]
pub use axum;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
