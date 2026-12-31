//! Contents of an answer as pieces of the one message that the API has.

use std::collections::HashSet;

use agent_framework_core::types::{
    AgentResponse, Arguments, Content, ContentKind, Error, ErrorKind, FinishReason, FunctionCall,
    JsonMap, Result, Role,
};
use agent_framework_core::{confirm_end, is_local_call};
use agent_framework_hosting::new_id;
use serde_json::{Value, json};

use crate::annotations::citations;
use crate::contents::error_text;

/// Turns contents into pieces of the message. All pieces together are the message, so an answer and its chunks say the same.
#[derive(Debug, Default)]
pub(super) struct Parts {
    /// How many signs the text has up to now, and how many it had when the current message or content began.
    signs: usize,
    start: usize,
    /// The text has no line break at its end.
    is_open: bool,
    has_audio: bool,
    notes: HashSet<String>,
}

fn no_form(text: &str) -> Error {
    Error::new(ErrorKind::AgentInvalidResponse, text)
}

/// Whether the reader sees messages with this role. The results of tools are not for the caller.
pub(super) fn is_shown(role: Option<&Role>) -> bool {
    role.is_none_or(|role| *role == Role::ASSISTANT)
}

impl Parts {
    /// Places in the text count from here on.
    pub(super) fn begin(&mut self) {
        self.start = self.signs;
    }

    /// The fields that this content adds. `None`: the API has no place for it, or it is empty.
    pub(super) fn piece(&mut self, content: &Content) -> Result<Option<JsonMap>> {
        let mut piece = JsonMap::new();
        match &content.kind {
            ContentKind::Text(text) if content.is_refusal() => {
                set(&mut piece, "refusal", &text.text);
            }
            ContentKind::Text(text) => {
                set(&mut piece, "content", &text.text);
                self.count(&text.text);
            }
            ContentKind::Error(_) => {
                let text = error_text(content).unwrap_or_default();
                self.line(&mut piece, &text);
            }
            ContentKind::Data(_) | ContentKind::Uri(_) => self.media(&mut piece, content),
            ContentKind::HostedFile(file) => self.line(&mut piece, &file.file_id),
            ContentKind::ApprovalRequest(_) => {
                return Err(no_form(
                    "The agent asks for an approval, and Chat Completions has no form for it. Use the Responses API.",
                ));
            }
            _ => {}
        }
        let notes = self.citations(content);
        if !notes.is_empty() {
            piece.insert("annotations".to_owned(), Value::Array(notes));
        }
        Ok((!piece.is_empty()).then_some(piece))
    }

    fn count(&mut self, text: &str) {
        self.signs += text.chars().count();
        if !text.is_empty() {
            self.is_open = !text.ends_with('\n');
        }
    }

    /// Something that is no text of the model gets a line of its own.
    fn line(&mut self, piece: &mut JsonMap, text: &str) {
        if text.is_empty() {
            return;
        }
        let before = if self.is_open { "\n" } else { "" };
        let text = format!("{before}{text}\n");
        self.count(&text);
        set(piece, "content", &text);
    }

    /// The first sound has a field of its own. For all else there is only the text: an address, or the data as an address.
    fn media(&mut self, piece: &mut JsonMap, content: &Content) {
        let Some(media) = content.as_media() else {
            return;
        };
        let is_sound = content
            .media_type()
            .is_some_and(|kind| kind.starts_with("audio/"));
        let data = content.base64_data().ok().flatten();
        if let Some(data) = data.filter(|_| is_sound && !self.has_audio) {
            self.has_audio = true;
            let name = media.name.clone().filter(|name| !name.is_empty());
            let property = |key: &str| content.additional_properties.get(key);
            let audio = json!({
                "id": name.unwrap_or_else(|| new_id("audio")),
                "data": data,
                "expires_at": property("expires_at").and_then(Value::as_i64).unwrap_or(0),
                "transcript": property("transcript").and_then(Value::as_str).unwrap_or_default(),
            });
            piece.insert("audio".to_owned(), audio);
            return;
        }
        self.line(piece, &media.uri);
    }

    /// The API has citations of web pages only. The places count from the begin of the whole text.
    fn citations(&mut self, content: &Content) -> Vec<Value> {
        let start = self.start;
        let notes = citations(content.annotations.as_deref()).into_iter();
        let notes =
            notes.filter(|note| note.get("type").is_some_and(|kind| kind == "url_citation"));
        let notes = notes.map(|note| {
            let place = |key: &str| {
                let place = note.get(key).and_then(Value::as_u64).unwrap_or(0);
                place.saturating_add(u64::try_from(start).unwrap_or(u64::MAX))
            };
            json!({"type": "url_citation", "url_citation": {
                "url": note.get("url"),
                "title": note.get("title"),
                "start_index": place("start_index"),
                "end_index": place("end_index"),
            }})
        });
        // A service can send the same one more than once.
        notes
            .filter(|note| self.notes.insert(note.to_string()))
            .collect()
    }
}

fn set(piece: &mut JsonMap, key: &str, text: &str) {
    if !text.is_empty() {
        piece.insert(key.to_owned(), Value::from(text));
    }
}

/// The calls that the caller must run. The agent ran the other ones itself, and the caller does not need to know them.
pub(super) fn open_calls(answer: &AgentResponse) -> Result<Vec<Value>> {
    let contents = || answer.messages.iter().flat_map(|message| &message.contents);
    let known: HashSet<&str> = contents()
        .filter_map(|content| content.as_function_call()?.id.as_deref())
        .collect();
    // Two calls can have the same id of the provider. So a result closes the call with its framework id. Only without such a call it
    // closes the ones with the id of the provider.
    let mut done = HashSet::new();
    let mut done_by_call_id = HashSet::new();
    for result in contents().filter_map(Content::as_function_result) {
        match result.id.as_deref().filter(|id| known.contains(id)) {
            Some(id) => done.insert(id),
            None => done_by_call_id.insert(result.call_id.as_str()),
        };
    }
    let mut calls = Vec::new();
    for content in contents().filter(|content| is_local_call(content)) {
        let ContentKind::FunctionCall(call) = &content.kind else {
            return Err(no_form(
                "The agent wants to use a computer, and Chat Completions has no form for it.",
            ));
        };
        let is_done = call.id.as_deref().is_some_and(|id| done.contains(id))
            || done_by_call_id.contains(call.call_id.as_str());
        if !is_done {
            calls.push(tool_call(call));
        }
    }
    if !calls.is_empty() {
        // The caller runs the calls. A cut or refused answer can have a wrong one.
        confirm_end(answer.finish_reason.as_ref(), true)?;
    }
    Ok(calls)
}

fn tool_call(call: &FunctionCall) -> Value {
    let arguments = match &call.arguments {
        None => String::new(),
        Some(Arguments::Text(text)) => text.clone(),
        Some(Arguments::Map(map)) => Value::Object(map.clone()).to_string(),
    };
    // A client reads the arguments as JSON.
    let arguments = if arguments.is_empty() {
        "{}".to_owned()
    } else {
        arguments
    };
    json!({
        "id": call.call_id,
        "type": "function",
        "function": {"name": call.name, "arguments": arguments},
    })
}

/// The word of the API for the end of the answer.
pub(super) fn finish_reason(answer: &AgentResponse, has_calls: bool) -> &'static str {
    let is = |reason: FinishReason| answer.finish_reason.as_ref() == Some(&reason);
    if has_calls {
        "tool_calls"
    } else if is(FinishReason::LENGTH) {
        "length"
    } else if is(FinishReason::CONTENT_FILTER) {
        "content_filter"
    } else {
        "stop"
    }
}
