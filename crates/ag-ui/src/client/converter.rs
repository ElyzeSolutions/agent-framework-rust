//! Events of a server become updates.

use agent_framework_core::types::{
    Annotation, ChatResponseUpdate, Content, ErrorContent, FinishReason, JsonMap, MergeMode, Role,
};
use serde_json::{Value, json};

use crate::json::{first, first_text, text_of};

/// The property of an update with an event `CUSTOM`.
pub(super) const CUSTOM_EVENT: &str = "ag_ui_custom_event";
/// The name of a `CUSTOM` event with notes for a message.
pub(super) const ANNOTATIONS: &str = "annotations";

/// Turns the events of an answer into updates, one after the other. An answer can have more than one run.
///
/// It takes the JSON as it came, because servers use old names too: the type can be in small letters, and the name of a tool can be
/// in `toolName`, `toolCallName` or `tool_call_name`.
///
/// ```
/// use agent_framework_ag_ui::EventConverter;
/// use serde_json::json;
///
/// let mut converter = EventConverter::default();
/// let event = json!({"type": "TEXT_MESSAGE_CONTENT", "messageId": "m1", "delta": "Hello"});
/// let update = event.as_object().and_then(|event| converter.convert(event));
/// assert_eq!(update.map(|update| update.text()), Some("Hello".to_owned()));
/// ```
#[derive(Debug, Clone, Default)]
pub struct EventConverter {
    /// The conversation, from `RUN_STARTED`.
    pub thread_id: Option<String>,
    /// The run, from `RUN_STARTED`.
    pub run_id: Option<String>,
    /// The call whose arguments come now.
    pub tool_call_id: Option<String>,
    /// The name of its tool.
    pub tool_name: Option<String>,
}

impl EventConverter {
    /// The update for one event. Many events say nothing for a conversation.
    pub fn convert(&mut self, event: &JsonMap) -> Option<ChatResponseUpdate> {
        let name = type_of(event);
        let kind = name.to_ascii_uppercase();
        if matches!(kind.as_str(), "RUN_STARTED" | "RUN_FINISHED" | "RUN_ERROR") {
            // A call without an end must not get the arguments of a later run.
            self.tool_call_id = None;
            self.tool_name = None;
        }
        match kind.as_str() {
            "RUN_STARTED" => {
                self.thread_id = text(event, "threadId");
                self.run_id = run_id_of(event);
                Some(self.about_run(Vec::new()))
            }
            "TEXT_MESSAGE_START" => Some(ChatResponseUpdate {
                message_id: text(event, "messageId"),
                ..of_model(Vec::new())
            }),
            "TEXT_MESSAGE_CONTENT" => {
                let delta = Content::text(text(event, "delta").unwrap_or_default());
                Some(ChatResponseUpdate {
                    message_id: text(event, "messageId"),
                    ..of_model(vec![delta.with_merge_mode(MergeMode::Append)])
                })
            }
            "TOOL_CALL_START" => {
                self.tool_call_id = call_id(event);
                self.tool_name = first_text(event, &["toolName", "toolCallName", "tool_call_name"]);
                Some(self.call(String::new()))
            }
            "TOOL_CALL_ARGS" => self.arguments(event),
            "TOOL_CALL_END" => {
                let id = call_id(event);
                if id.is_none() || self.tool_call_id.is_none() || id == self.tool_call_id {
                    self.tool_call_id = None;
                    self.tool_name = None;
                }
                None
            }
            "TOOL_CALL_RESULT" => {
                let filled = |name: &str| event.get(name).filter(|value| !value.is_null());
                let result = filled("result").or_else(|| filled("content"));
                let result = result.cloned().unwrap_or_default();
                let id = call_id(event).unwrap_or_default();
                let mut update =
                    ChatResponseUpdate::new(vec![Content::function_result(id, result)]);
                update.role = Some(Role::TOOL);
                Some(update)
            }
            "RUN_FINISHED" => Some(self.finished(event)),
            "RUN_ERROR" => Some(self.about_run(vec![error(event)])),
            "CUSTOM" | "CUSTOM_EVENT" => Some(self.custom(event, name)),
            _ => None,
        }
    }

    fn arguments(&mut self, event: &JsonMap) -> Option<ChatResponseUpdate> {
        if let Some(id) = call_id(event) {
            match self.tool_call_id.as_ref().filter(|open| !open.is_empty()) {
                // Arguments of another call must never go to this one.
                Some(open) if *open != id => {
                    // Safe in a log: `open` is the id of a call.
                    tracing::warn!(
                        call_id = id,
                        open_call_id = open,
                        "Ignoring TOOL_CALL_ARGS for a call that is not open"
                    );
                    return None;
                }
                Some(_) => {}
                None => self.tool_call_id = Some(id),
            }
        }
        Some(self.call(text(event, "delta").unwrap_or_default()))
    }

    fn call(&self, arguments: String) -> ChatResponseUpdate {
        let id = self.tool_call_id.clone().unwrap_or_default();
        let name = self.tool_name.clone().unwrap_or_default();
        let call = Content::function_call(id, name, arguments);
        of_model(vec![call.with_merge_mode(MergeMode::Append)])
    }

    fn finished(&self, event: &JsonMap) -> ChatResponseUpdate {
        let mut more = JsonMap::new();
        for name in ["interrupt", "outcome", "result"] {
            if let Some(value) = event.get(name) {
                more.insert(name.to_owned(), value.clone());
            }
        }
        match event.get("outcome") {
            None => {}
            Some(Value::Object(outcome)) => {
                let is_interrupt = outcome.get("type").is_some_and(|kind| kind == "interrupt");
                if let Some(list @ Value::Array(_)) = outcome.get("interrupts")
                    && is_interrupt
                {
                    more.insert("interrupts".to_owned(), list.clone());
                }
            }
            Some(_) => {
                tracing::warn!("RUN_FINISHED outcome should be an object. It stays as it is.");
            }
        }
        let mut update = self.about_run(Vec::new());
        update.finish_reason = Some(FinishReason::STOP);
        update
            .additional_properties
            .get_or_insert_default()
            .extend(more);
        update
    }

    /// The event stays readable for the program. Notes for a message become notes again.
    fn custom(&self, event: &JsonMap, raw_type: &str) -> ChatResponseUpdate {
        let value = event.get("value").unwrap_or(&Value::Null);
        let mut update = self.about_run(Vec::new());
        update.additional_properties.get_or_insert_default().insert(
            CUSTOM_EVENT.to_owned(),
            json!({"name": event.get("name"), "value": value, "raw_type": raw_type}),
        );
        if event.get("name").is_none_or(|name| name != ANNOTATIONS) {
            return update;
        }
        let Some((message_id, notes)) = read_annotations(value) else {
            tracing::warn!(
                "Invalid annotations custom event: expected messageId and an annotations array"
            );
            return update;
        };
        update.message_id = Some(message_id);
        if !notes.is_empty() {
            let mut text = Content::text("").with_merge_mode(MergeMode::Append);
            text.annotations = Some(notes);
            update.contents.push(text);
        }
        update
    }

    /// An update with the ids of the run.
    fn about_run(&self, contents: Vec<Content>) -> ChatResponseUpdate {
        let ids = [("thread_id", &self.thread_id), ("run_id", &self.run_id)];
        let ids = ids.map(|(name, id)| (name.to_owned(), json!(id)));
        ChatResponseUpdate {
            additional_properties: Some(JsonMap::from_iter(ids)),
            ..of_model(contents)
        }
    }
}

/// The type of an event, as the server wrote it.
pub(super) fn type_of(event: &JsonMap) -> &str {
    event
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

pub(super) fn run_id_of(event: &JsonMap) -> Option<String> {
    text(event, "runId")
}

fn of_model(contents: Vec<Content>) -> ChatResponseUpdate {
    ChatResponseUpdate {
        role: Some(Role::ASSISTANT),
        ..ChatResponseUpdate::new(contents)
    }
}

fn text(event: &JsonMap, name: &str) -> Option<String> {
    let value = event.get(name).filter(|value| !value.is_null());
    value.map(text_of)
}

fn call_id(event: &JsonMap) -> Option<String> {
    text(event, "toolCallId").or_else(|| text(event, "tool_call_id"))
}

fn error(event: &JsonMap) -> Content {
    let message = text(event, "message").unwrap_or_else(|| "Unknown error".to_owned());
    let code = first(event, &["code"]);
    ErrorContent {
        message: Some(message),
        error_code: Some(code.map_or_else(|| "RUN_ERROR".to_owned(), text_of)),
        ..ErrorContent::default()
    }
    .into()
}

/// `{"messageId": .., "annotations": [{..}]}`
fn read_annotations(value: &Value) -> Option<(String, Vec<Annotation>)> {
    let id = value
        .get("messageId")?
        .as_str()
        .filter(|id| !id.is_empty())?;
    let notes = value.get("annotations")?.as_array()?;
    let notes = notes
        .iter()
        .map(|note| Some(Annotation(note.as_object()?.clone())));
    Some((id.to_owned(), notes.collect::<Option<_>>()?))
}
