//! Fakes for the tests of this workspace: a model and an HTTP service that give prepared
//! answers, an observer that remembers, an inbox and a clock.
//!
//! Nothing here calls a network. The package is not published.

mod acting;
mod agent;
mod client;
mod confirm;
mod ears;
mod faults;
mod held;
mod history_rule;
mod left_out;
mod links;
mod logs;
mod passes_on;
mod play;
mod private;
mod record;
mod run;
mod scripted;
mod session;
mod small_agent;
mod socket;
#[cfg(feature = "agent")]
mod sweep;
mod tools;
mod transport;

use agent_framework_core::PartialRun;
use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, Content, Error, Message, Role,
};

pub use acting::{Act, ActingAgent, agent_update, text_updates};
pub use agent::{AgentPlayed, FakeAgent, history, play_agent, restored};
pub use client::{BROKE_OUT, FakeClient, Reply};
pub use confirm::check_no_local_call;
pub use ears::Ears;
pub use faults::{Fault, Requests, StrictPairs, broken_pair};
pub use held::{Decision, checks_output};
pub use history_rule::check_history_rule;
pub use left_out::{check_left_out, left_out_warnings, middleware_of_all_kinds};
pub use links::symlink;
pub use logs::Logs;
pub use passes_on::check_passes_on;
pub use play::{Play, Played, in_time, options};
pub use private::{in_another_process, sensitive_values};
pub use record::{Line, Measured, Recorder, Recording, SpanRecord};
pub use run::{Events, Inbox, ManualClock};
pub use scripted::{AgentReply, ScriptedAgent};
pub use session::{SessionLog, describe, recorded, recorded_results, reloaded, saved_history};
pub use small_agent::TestAgent;
pub use socket::FakeSocket;
#[cfg(feature = "agent")]
pub use sweep::{
    HistorySweep, SweptPlace, TroubledHistory, WriteTrouble, WriteTroubles, check_forgotten_calls,
};
pub use tools::{failing_tool, tool};
pub use transport::{FakeTransport, HttpReply};

/// An answer of the model with these parts in one message.
#[must_use]
pub fn answer(contents: Vec<Content>) -> ChatResponse {
    ChatResponse::new(vec![Message::new(Role::ASSISTANT, contents)])
}

/// An answer of the model with one text.
pub fn say(text: impl Into<String>) -> ChatResponse {
    answer(vec![Content::text(text)])
}

/// One update of the model.
#[must_use]
pub fn update(contents: Vec<Content>) -> ChatResponseUpdate {
    let mut update = ChatResponseUpdate::new(contents);
    update.role = Some(Role::ASSISTANT);
    update
}

/// What a failed run had made. It is empty when the error has no such detail.
#[must_use]
pub fn partial(error: &Error) -> PartialRun {
    error.detail::<PartialRun>().cloned().unwrap_or_default()
}

/// All parts of all messages.
pub fn contents<'a>(messages: impl IntoIterator<Item = &'a Message>) -> Vec<&'a Content> {
    let messages = messages.into_iter();
    messages.flat_map(|message| &message.contents).collect()
}

/// The type names of all parts of all messages.
pub fn kinds<'a>(messages: impl IntoIterator<Item = &'a Message>) -> Vec<&'a str> {
    let contents = contents(messages).into_iter();
    contents.map(Content::type_name).collect()
}

/// Each result with its `call_id` and its text.
pub fn results<'a>(messages: impl IntoIterator<Item = &'a Message>) -> Vec<(&'a str, &'a str)> {
    let contents = contents(messages).into_iter();
    contents
        .filter_map(Content::as_function_result)
        .map(|result| (result.call_id.as_str(), result.text()))
        .collect()
}
