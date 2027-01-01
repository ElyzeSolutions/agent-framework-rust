//! Where the answer of an agent goes.

use agent_framework_core::types::{
    AgentResponse, Content, ContentKind, Message, OpenCalls, Result,
};

use crate::action::fields::Fields;
use crate::action::json_text::json_of;
use crate::action::term::Term;
use crate::message;
use crate::value::{Record, Value};
use crate::workflow::Call;

/// The output of an agent in a definition.
pub(super) struct Output {
    messages: Option<String>,
    object: Option<String>,
    text: Option<String>,
    /// True shows the text to the user.
    auto_send: Term,
}

impl Output {
    /// Reads `output.messages`, `output.responseObject`, `output.property` or `resultProperty`, and `output.autoSend`.
    pub(super) fn read(fields: Fields<'_>) -> Result<Self> {
        let output = fields.inner("output");
        let read = |name| match output {
            Some(output) => output.short_variable(name),
            None => Ok(None),
        };
        let property = output
            .map(|output| output.variable("property"))
            .transpose()?;
        Ok(Self {
            messages: read("messages")?,
            object: read("responseObject")?,
            text: match property.flatten() {
                Some(path) => Some(path),
                None => fields.variable("resultProperty")?,
            },
            auto_send: auto_send(output),
        })
    }

    pub(super) fn is_shown(&self, call: &Call) -> Result<bool> {
        Ok(self.auto_send.value(&call.state)?.is_truthy())
    }

    /// Writes the answer into the variables.
    pub(super) fn keep(&self, call: &mut Call, name: &str, answer: &AgentResponse) -> Result<()> {
        let text = answer.text();
        let messages = answer.messages.iter().map(message::to_value);
        let messages = Value::Table(messages.collect::<Result<_>>()?);
        let calls = open_calls(answer);
        let calls = calls
            .iter()
            .map(|call| Ok(serde_json::to_value(call)?.into()));
        let state = &mut call.state;
        state.set_agent(
            Record::new()
                .with("response", text.as_str())
                .with("name", name)
                .with("text", text.as_str())
                .with("messages", messages.clone())
                .with("toolCalls", Value::Table(calls.collect::<Result<_>>()?)),
        )?;
        let last = Record::new().with("Text", text.as_str());
        state.set("System.LastMessage", last)?;
        if let Some(path) = &self.messages {
            let is_empty = messages.as_table().is_none_or(<[Value]>::is_empty);
            let value = if is_empty {
                text.as_str().into()
            } else {
                messages
            };
            state.set(path, value)?;
        }
        if let Some(path) = &self.object {
            state.set(path, object_of(&text))?;
        }
        if let Some(path) = &self.text {
            state.set(path, text)?;
        }
        Ok(())
    }
}

/// The JSON of a text. Without JSON it is the text itself.
fn object_of(text: &str) -> Value {
    if text.trim().is_empty() {
        return Value::Blank;
    }
    if let Some(json) = json_of(text) {
        return json.into();
    }
    tracing::warn!("The answer of the agent has no JSON, so 'responseObject' gets its text");
    text.into()
}

/// `autoSend` is true without the field, and false when it is empty.
pub(in crate::action) fn auto_send(output: Option<Fields<'_>>) -> Term {
    let is_there = output.is_some_and(|output| output.record.get("autoSend").is_some());
    let term = output.and_then(|output| output.term("autoSend"));
    term.unwrap_or(Term::Fixed((!is_there).into()))
}

/// The calls of an answer that have no result in it.
pub(super) fn open_calls(answer: &AgentResponse) -> Vec<Content> {
    calls_without_results(&answer.messages)
        .into_iter()
        .cloned()
        .collect()
}

pub(super) fn calls_without_results(messages: &[Message]) -> Vec<&Content> {
    let mut open = OpenCalls::default();
    let contents = messages.iter().flat_map(|message| &message.contents);
    for (place, content) in contents.enumerate() {
        match &content.kind {
            ContentKind::FunctionCall(call) => {
                open.open(call, (place, content));
            }
            ContentKind::FunctionResult(result) => {
                open.close(result);
            }
            _ => {}
        }
    }
    let mut open: Vec<_> = open.into_values().collect();
    open.sort_unstable_by_key(|(place, _)| *place);
    open.into_iter().map(|(_, content)| content).collect()
}
