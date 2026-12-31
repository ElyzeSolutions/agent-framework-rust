//! What a session has after a run.

use agent_framework_core::types::{Content, Message, Result};
use agent_framework_core::{BoxFuture, HistoryStore, Session, keys};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The history in the session, in the form of the Python version.
#[derive(Debug, Clone, Default)]
pub struct SessionLog;

#[derive(Default, Serialize, Deserialize)]
struct Log {
    messages: Vec<Message>,
}

impl HistoryStore for SessionLog {
    fn id(&self) -> &str {
        keys::HISTORY
    }

    fn load<'a>(&'a self, session: &'a Session) -> BoxFuture<'a, Result<Vec<Message>>> {
        Box::pin(async {
            session.read(keys::HISTORY, |log: Option<&Log>| {
                log.map_or_default(|log| log.messages.clone())
            })
        })
    }

    fn save<'a>(
        &'a self,
        session: &'a Session,
        messages: &'a [Message],
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async {
            session.update(keys::HISTORY, |log: &mut Log| {
                log.messages.extend_from_slice(messages);
            })
        })
    }
}

/// The messages of the history in the session.
#[must_use]
pub fn saved_history(session: &Session) -> Vec<Message> {
    let read = session.read(keys::HISTORY, |log: Option<&Log>| {
        log.map(|log| log.messages.clone())
    });
    read.ok().flatten().unwrap_or_default()
}

/// A program saves the session as a text and loads it again.
///
/// # Panics
///
/// The session has no JSON form.
#[must_use]
#[expect(clippy::expect_used, reason = "only tests call this")]
pub fn reloaded(session: &Session) -> Session {
    let text = serde_json::to_string(session).expect("the session has a JSON form");
    serde_json::from_str(&text).expect("the session can be read")
}

/// The calls and results in the record of failed runs, as a program sees them in the JSON of the session.
#[must_use]
pub fn recorded(session: &Session) -> Vec<Message> {
    let state = session.state().unwrap_or_default();
    let runs = state
        .get(keys::SETTLEMENT)
        .and_then(|record| record["runs"].as_array());
    let messages = runs
        .into_iter()
        .flatten()
        .filter_map(|run| run["messages"].as_array())
        .flatten();
    messages
        .filter_map(|message| Message::deserialize(message).ok())
        .collect()
}

/// Each result in the record: its `call_id`, its text and its error.
#[must_use]
pub fn recorded_results(session: &Session) -> Vec<(String, String, Option<String>)> {
    let messages = recorded(session);
    let contents = crate::contents(&messages).into_iter();
    let results = contents.filter_map(Content::as_function_result);
    results
        .map(|result| {
            (
                result.call_id.clone(),
                result.text().to_owned(),
                result.exception.clone(),
            )
        })
        .collect()
}

/// Each part of the messages as `role:type:call_id` or `role:text:the text`.
pub fn describe<'a>(messages: impl IntoIterator<Item = &'a Message>) -> Vec<String> {
    let mut parts = Vec::new();
    for message in messages {
        for content in &message.contents {
            let name = content.type_name();
            let detail = if let Some(text) = content.as_text() {
                Some(text.to_owned())
            } else if let Some(call) = content.as_function_call() {
                Some(call.call_id.clone())
            } else if let Some(result) = content.as_function_result() {
                Some(result.call_id.clone())
            } else {
                call_of(content)
            };
            let detail = detail.map_or_default(|detail| format!(":{detail}"));
            parts.push(format!("{}:{name}{detail}", message.role));
        }
    }
    parts
}

/// The `call_id` of the call in a question to a person or in its answer.
fn call_of(content: &Content) -> Option<String> {
    let value = serde_json::to_value(content).unwrap_or(json!(null));
    let call_id = value.get("function_call")?.get("call_id")?;
    call_id
        .as_str()
        .map(str::to_owned)
        .or(Some(Value::Null.to_string()))
}
