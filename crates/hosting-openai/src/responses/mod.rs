//! Agents behind the Responses API of OpenAI.
//!
//! The functions here know no server: [`responses_to_run`] turns the body of a request into a run, and [`responses_from_run`] or
//! [`responses_from_streaming_run`] turn the run into an answer or into events. A program with its own routes uses them together with
//! [`AgentState`](agent_framework_hosting::AgentState).
//!
//! [`ResponsesServer`] is the whole API on top of it: it keeps answers and sessions for their owner, runs answers in the background, and
//! gives a router with the feature `axum`.

mod event;
mod input;
mod output;
mod payload;
mod request;
mod server;
mod session;
mod stream;
#[cfg(feature = "axum")]
mod web;

pub use event::ResponseEvent;
pub use input::messages_from_responses_input;
pub use output::MediaRule;
#[cfg(feature = "workflows")]
pub use output::StepRule;
pub use payload::ResponseHead;
pub use request::{ResponsesRun, create_conversation_id, create_response_id, responses_to_run};
pub use server::{ResponseReader, ResponsesReply, ResponsesServer, ResponsesSettings};
pub use session::{Continuation, responses_session_id};
pub use stream::{ResponseEvents, responses_from_run, responses_from_streaming_run};
