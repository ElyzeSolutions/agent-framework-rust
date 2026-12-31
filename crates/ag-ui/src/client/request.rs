//! What the client sends.

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use serde::Serialize;
use serde_json::{Value, json};

use crate::json::is_filled;
use crate::protocol::{Interrupt, ResumeEntry, ResumeStatus, read_answer_list};

/// One request to a server. All fields that the protocol wants are always sent.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunCall {
    /// The id of the conversation.
    pub thread_id: String,
    /// The id of the run.
    pub run_id: String,
    /// The messages in the form of the protocol, see [`messages_to_json`](crate::messages_to_json).
    pub messages: Vec<JsonMap>,
    /// The state that the agent and the client share.
    pub state: Option<JsonMap>,
    /// The tools that the client runs, see [`tools_to_json`](crate::tools_to_json).
    pub tools: Vec<Value>,
    /// Facts for the agent.
    pub context: Vec<JsonMap>,
    /// More values for the agent.
    pub forwarded_props: Option<JsonMap>,
    /// The questions that the client knows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub available_interrupts: Option<Vec<Interrupt>>,
    /// The answers to the questions of the last run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resume: Option<Vec<ResumeEntry>>,
}

impl RunCall {
    /// A request with messages alone.
    pub fn new(
        thread_id: impl Into<String>,
        run_id: impl Into<String>,
        messages: Vec<JsonMap>,
    ) -> Self {
        Self {
            thread_id: thread_id.into(),
            run_id: run_id.into(),
            messages,
            ..Self::default()
        }
    }
}

/// Reads questions from JSON, also from the old form with `type` in place of `reason`.
///
/// # Errors
///
/// An entry has no id, or a field has a wrong type.
pub fn read_interrupts(interrupts: &Value) -> Result<Vec<Interrupt>> {
    let Value::Array(interrupts) = interrupts else {
        return Err(wrong("`available_interrupts` is not a list."));
    };
    let read = |interrupt: &Value| {
        let mut interrupt = interrupt.clone();
        if let Some(fields) = interrupt.as_object_mut()
            && !fields.contains_key("reason")
        {
            let reason = match fields.remove("type") {
                None | Some(Value::Null) => json!("input_required"),
                Some(kind) if kind == "request_info" => json!("input_required"),
                Some(kind) => kind,
            };
            fields.insert("reason".to_owned(), reason);
        }
        serde_json::from_value(interrupt).map_err(|error| {
            wrong("An entry of `available_interrupts` is not a question.").with_source(error)
        })
    };
    interrupts.iter().map(read).collect()
}

/// Reads answers from JSON: a list, an object around a list in `interrupts` or `interrupt`, or one answer alone.
///
/// An old answer has its value in `value` or `response`, or beside the id.
///
/// # Errors
///
/// It is no list of answers, or an answer names no question.
pub fn read_resume(resume: Value) -> Result<Vec<ResumeEntry>> {
    // The error of the reader can repeat what a person said.
    let entries = read_answer_list(resume).ok().flatten();
    let mut entries = entries.ok_or_else(|| wrong("`resume` is not a list of answers."))?;
    for entry in &mut entries {
        let is_empty = entry
            .payload
            .as_ref()
            .is_some_and(|payload| !is_filled(payload));
        if entry.status == ResumeStatus::Cancelled && is_empty {
            entry.payload = None;
        }
    }
    Ok(entries)
}

fn wrong(text: &str) -> Error {
    Error::new(ErrorKind::ChatClientInvalidRequest, text)
}
