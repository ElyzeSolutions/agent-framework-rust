//! One message of the framework becomes the messages of the service.
//!
//! The service has a message for each result of a tool. The texts and the calls of one turn of the model are one message: some services
//! want the reasoning beside both.

use std::borrow::Cow;

use agent_framework_core::types::{
    Content, ContentKind, FunctionCall, FunctionResult, JsonMap, Message, ReasoningContent, Result,
    Role,
};
use serde_json::{Value, json};

use super::CompletionDialect;
use super::parts::part;
use super::unknown;
use crate::request::calls::{arguments, json_text};
use crate::request::item::{Item, fact, is_set};
use crate::request::parts::{BREAKPOINT, with_breakpoint};

pub(super) const REASONING: &str = "reasoning_details";

/// `is_cached`: this message is the end of what the service keeps in its cache.
pub(super) fn write(
    message: &Message,
    is_cached: bool,
    dialect: &dyn CompletionDialect,
) -> Result<Vec<JsonMap>> {
    let is_system = message.role == Role::SYSTEM || message.role == Role::DEVELOPER;
    let mut out = if is_system {
        system(message).into_iter().collect()
    } else {
        Turn::new(message, dialect).write()?
    };
    out.iter_mut().for_each(flatten);
    if is_cached {
        end_cached_part(message, out.last_mut());
    }
    dialect.message(message, &mut out)?;
    Ok(out)
}

/// Instructions are one text, because some services refuse a list there. Only a mark for the cache needs a list.
fn system(message: &Message) -> Option<JsonMap> {
    let texts = message.contents.iter().filter_map(|content| {
        let text = content.as_text().filter(|text| !text.is_empty())?;
        let item = Item::new("text").with("text", text);
        Some(Value::from(with_breakpoint(item, content)))
    });
    let parts: Vec<_> = texts.collect();
    if parts.is_empty() {
        return None;
    }
    let mut out = start(message);
    out.insert("content".to_owned(), parts.into());
    Some(out)
}

/// A part of the instructions that the program gave as JSON, in the form of this API or of the Responses API.
pub(super) fn instruction_part(part: &Value) -> Option<Content> {
    let text = part.as_str().or_else(|| part.get("text")?.as_str())?;
    let content = Content::text(text);
    Some(match part.get(BREAKPOINT) {
        Some(mark) => content.with_property(BREAKPOINT, mark.clone()),
        None => content,
    })
}

/// The fields that each message has.
fn start(message: &Message) -> JsonMap {
    let mut out = JsonMap::new();
    out.insert("role".to_owned(), message.role.as_str().into());
    let name = message.author_name.as_deref().map(author);
    if let Some(name) = name.filter(|name| !name.is_empty() && message.role != Role::TOOL) {
        out.insert("name".to_owned(), name.into());
    }
    out
}

/// The service accepts only some letters in a name, and refuses the whole request for another one.
fn author(name: &str) -> String {
    const LONGEST: usize = 64;
    let allowed = name
        .chars()
        .filter(|char| char.is_ascii_alphanumeric() || *char == '_');
    allowed.take(LONGEST).collect()
}

/// One message of a person, of the model or of a tool.
struct Turn<'a> {
    message: &'a Message,
    dialect: &'a dyn CompletionDialect,
    out: Vec<JsonMap>,
    /// The last message has only a text or calls of the model, so more of them can join it.
    is_open: bool,
    /// Reasoning that waits for the message to which it belongs.
    reasoning: JsonMap,
    refusal: Option<String>,
}

impl<'a> Turn<'a> {
    fn new(message: &'a Message, dialect: &'a dyn CompletionDialect) -> Self {
        Self {
            message,
            dialect,
            out: Vec::new(),
            is_open: false,
            reasoning: JsonMap::new(),
            refusal: None,
        }
    }

    fn write(mut self) -> Result<Vec<JsonMap>> {
        for content in &self.message.contents {
            self.add(content)?;
        }
        if !self.reasoning.is_empty() {
            let reasoning = std::mem::take(&mut self.reasoning);
            // The result of a tool cannot have a reasoning.
            let is_result = |message: &JsonMap| message.contains_key("tool_call_id");
            if let Some(last) = self.out.iter_mut().rfind(|it| !is_result(it)) {
                last.extend(reasoning);
            } else {
                let mut alone = self.start();
                alone.insert("content".to_owned(), "".into());
                alone.extend(reasoning);
                self.out.push(alone);
            }
        }
        match self.refusal.take() {
            None => Ok(self.out),
            Some(refusal) => Ok(self.with_refusal(refusal)),
        }
    }

    fn start(&self) -> JsonMap {
        let mut out = start(self.message);
        let details = fact(&self.message.additional_properties, REASONING, REASONING);
        if let Some(details) = details.filter(|details| is_set(details)) {
            out.insert(REASONING.to_owned(), details.clone());
        }
        out
    }

    /// Adds a message with one field. The reasoning before it belongs to it.
    fn push(&mut self, field: &str, value: Value, is_open: bool) {
        let mut out = self.start();
        out.insert(field.to_owned(), value);
        out.append(&mut self.reasoning);
        self.out.push(out);
        self.is_open = is_open;
    }

    fn add(&mut self, content: &'a Content) -> Result<()> {
        let is_assistant = self.message.role == Role::ASSISTANT;
        match &content.kind {
            // They are for the framework and not for the model.
            ContentKind::ApprovalRequest(_) | ContentKind::ApprovalResponse(_) => {}
            ContentKind::FunctionCall(call) => self.add_call(function(call), is_assistant),
            ContentKind::FunctionResult(result) => {
                // A result is always a message of a tool, also when it came in a message of somebody else.
                let result = json!({
                    "role": "tool",
                    "tool_call_id": result.call_id,
                    "content": result_text(result),
                });
                if let Value::Object(result) = result {
                    self.out.push(result);
                }
                self.is_open = false;
            }
            ContentKind::Reasoning(reasoning) => self.add_reasoning(reasoning),
            ContentKind::Text(body) if is_assistant && content.is_refusal() => {
                self.refusal.get_or_insert_default().push_str(&body.text);
            }
            kind => {
                // Only the model calls a tool.
                if let Some(call) = unknown::saved(content).filter(|_| is_assistant) {
                    self.add_call(call.clone().into(), is_assistant);
                    return Ok(());
                }
                let Some(part) = part(&self.message.role, content)? else {
                    return Ok(());
                };
                let is_text = matches!(kind, ContentKind::Text(_)) && is_assistant;
                let last = self.out.last_mut().filter(|_| self.is_open && is_text);
                match last.filter(|last| !last.contains_key("content")) {
                    // A stream can bring the calls before the text of the same turn.
                    Some(last) => {
                        last.insert("content".to_owned(), vec![part].into());
                    }
                    None => self.push("content", vec![part].into(), is_text),
                }
            }
        }
        Ok(())
    }

    fn add_call(&mut self, call: Value, is_assistant: bool) {
        if let Some(last) = self.out.last_mut() {
            if let Some(Value::Array(calls)) = last.get_mut("tool_calls") {
                calls.push(call);
                return;
            }
            if self.is_open {
                last.insert("tool_calls".to_owned(), vec![call].into());
                return;
            }
        }
        self.push("tool_calls", vec![call].into(), is_assistant);
    }

    fn add_reasoning(&mut self, reasoning: &ReasoningContent) {
        let details = reasoning.protected_data.as_deref();
        // The data of another service is often no JSON. It means nothing here.
        let details = details.and_then(|details| serde_json::from_str::<Value>(details).ok());
        let details = details.filter(|details| !details.is_null());
        let has_details = details.is_some();
        if let Some(details) = details {
            self.reasoning.insert(REASONING.to_owned(), details);
        }
        let Some(text) = &reasoning.text else {
            return;
        };
        if let Some(field) = self.dialect.reasoning_field() {
            if let Some(Value::String(known)) = self.reasoning.get_mut(field) {
                known.push_str(text);
            } else {
                let text = text.as_str().into();
                self.reasoning.insert(field.to_owned(), text);
            }
        } else if !has_details {
            let part = Item::new("text").with("text", text.as_str());
            self.push("content", vec![Value::from(part)].into(), false);
        }
    }

    /// The service has one field for a refusal, so all messages of the model become one.
    fn with_refusal(self, refusal: String) -> Vec<JsonMap> {
        let start = self.start();
        let is_model = |message: &JsonMap| message.get("role") == Some(&"assistant".into());
        let mut out: Vec<JsonMap> = Vec::with_capacity(self.out.len() + 1);
        let mut place = None;
        for message in self.out {
            let known = place.and_then(|place: usize| out.get_mut(place));
            if let Some(known) = known.filter(|_| is_model(&message)) {
                join(known, message);
                continue;
            }
            if is_model(&message) {
                place = Some(out.len());
            }
            out.push(message);
        }
        if let Some(message) = place.and_then(|place| out.get_mut(place)) {
            message.insert("refusal".to_owned(), refusal.into());
        } else {
            let mut alone = start;
            alone.insert("content".to_owned(), Value::Null);
            alone.insert("refusal".to_owned(), refusal.into());
            out.push(alone);
        }
        out
    }
}

fn function(call: &FunctionCall) -> Value {
    json!({
        "id": call.call_id,
        "type": "function",
        "function": {"name": call.name, "arguments": arguments(call.arguments.as_ref())},
    })
}

/// Adds a message of the model to an earlier one. Lists become longer, and each other field keeps its first value.
fn join(known: &mut JsonMap, message: JsonMap) {
    for (key, value) in message {
        match (known.get_mut(&key), value) {
            (Some(Value::Array(known)), Value::Array(mut more)) if key != REASONING => {
                known.append(&mut more);
            }
            (Some(_), _) => {}
            (None, value) => {
                known.insert(key, value);
            }
        }
    }
}

/// The text of a result. The text of an exception never goes to the model.
fn result_text(result: &FunctionResult) -> Cow<'_, str> {
    let items = result.items.as_deref().unwrap_or_default();
    let is_file = |item: &&Content| matches!(item.kind, ContentKind::Data(_) | ContentKind::Uri(_));
    let left_out = items.iter().filter(is_file).count();
    if left_out > 0 {
        let call_id = result.call_id.as_str();
        // Safe in a log: `left_out` is a number.
        tracing::warn!(
            call_id,
            left_out,
            "the Chat Completions API does not support rich content (images, audio) in tool results, so it is not sent"
        );
    }
    if !items.is_empty() {
        let texts: Vec<_> = items.iter().filter_map(Content::as_text).collect();
        return texts.join("\n").into();
    }
    match &result.result {
        None | Some(Value::Null) => "".into(),
        Some(Value::String(text)) => text.into(),
        Some(value) => json_text(value).into(),
    }
}

/// Texts alone become one text, because some services cannot read a list. A mark for the cache needs the list.
fn flatten(message: &mut JsonMap) {
    let Some(Value::Array(parts)) = message.get("content") else {
        return;
    };
    let text = |part: &Value| {
        let is_plain = part.get("type")? == "text" && part.get(BREAKPOINT).is_none();
        part.get("text")?
            .as_str()
            .filter(|_| is_plain)
            .map(str::to_owned)
    };
    if let Some(texts) = parts.iter().map(text).collect::<Option<Vec<_>>>() {
        message.insert("content".to_owned(), texts.join("\n").into());
    }
}

/// Marks the last part of a message as the end of what the service keeps in its cache. Only an input can have the mark.
fn end_cached_part(message: &Message, written: Option<&mut JsonMap>) {
    let is_input = message.role != Role::ASSISTANT && message.role != Role::TOOL;
    let content = written.and_then(|written| written.get_mut("content"));
    let Some(content) = content.filter(|_| is_input) else {
        tracing::debug!("this message cannot be the end of the cached part");
        return;
    };
    if let Value::String(text) = content {
        *content = json!([{"type": "text", "text": text}]);
    }
    let parts = content.as_array_mut();
    if let Some(Value::Object(last)) = parts.and_then(|parts| parts.last_mut()) {
        last.entry(BREAKPOINT)
            .or_insert_with(|| json!({"mode": "explicit"}));
    }
}
