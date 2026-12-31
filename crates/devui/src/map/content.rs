//! The events for each content that is no text.

use agent_framework_core::types::{
    ApprovalRequest, Arguments, Content, ContentKind, FunctionCall, FunctionResult, MediaContent,
    UsageDetails,
};
use serde_json::{Value, json};

use super::{Mapper, short_id, timestamp};
use crate::input::path_of;
use crate::json::Json as _;

/// The files that the screen can play or show.
const FILES: [&str; 10] = [
    "application/pdf",
    "audio/mp3",
    "audio/wav",
    "audio/m4a",
    "audio/ogg",
    "audio/flac",
    "audio/aac",
    "audio/mpeg",
    "video/mp4",
    "video/webm",
];

impl Mapper {
    pub(super) fn push_content(&mut self, content: &Content) {
        match &content.kind {
            ContentKind::Text(text) => self.push_plain(&text.text),
            ContentKind::Reasoning(reasoning) => {
                let text = reasoning.text.as_deref().unwrap_or_default();
                self.push(json!({
                    "type": "response.reasoning_text.delta",
                    "item_id": self.item_id,
                    "output_index": self.place(),
                    "content_index": self.content,
                    "delta": text,
                }));
            }
            ContentKind::FunctionCall(call) => self.push_call(call),
            ContentKind::FunctionResult(result) => self.push_result(result),
            ContentKind::Error(error) => {
                let message = error.message.as_deref().unwrap_or("Unknown error");
                let code = error.error_code.as_deref();
                self.push(
                    json!({ "type": "error", "message": message, "code": code, "param": null }),
                );
            }
            ContentKind::Usage(usage) => self.add_usage(&usage.usage_details),
            ContentKind::Data(media) => self.push_media(media, true),
            ContentKind::Uri(media) => self.push_media(media, false),
            ContentKind::HostedFile(file) => self.push_fact(content, "file_id", &file.file_id),
            ContentKind::HostedVectorStore(store) => {
                self.push_fact(content, "vector_store_id", &store.vector_store_id);
            }
            ContentKind::ApprovalRequest(request) => self.push_question(content, request),
            ContentKind::ApprovalResponse(response) => self.push(json!({
                "type": "response.function_approval.responded",
                "request_id": response.id,
                "approved": response.approved,
                "item_id": self.item_id,
                "output_index": self.place(),
            })),
            ContentKind::Other(other) => {
                let text = format!("Warning: Unknown content type: {}\n", other.type_name);
                self.push_plain(&text);
            }
            // The work of the provider, for example a search. It is not a part of the answer, so it goes to the list of the traces.
            _ => {
                let data = json!({
                    "content_type": content.type_name(),
                    "content": content.to_json(),
                    "timestamp": timestamp(),
                });
                self.push_trace(&data, None);
            }
        }
    }

    pub(super) fn add_usage(&mut self, usage: &UsageDetails) {
        match &mut self.usage {
            Some(all) => *all += usage,
            None => self.usage = Some(usage.clone()),
        }
    }

    /// A text that belongs to no message.
    fn push_plain(&mut self, text: &str) {
        self.push(json!({
            "type": "response.output_text.delta",
            "item_id": self.item_id,
            "output_index": self.place(),
            "content_index": self.content,
            "delta": text,
            "logprobs": [],
        }));
    }

    fn push_fact(&mut self, content: &Content, name: &str, value: &str) {
        let data =
            json!({ "content_type": content.type_name(), name: value, "timestamp": timestamp() });
        self.push_trace(&data, None);
    }

    fn push_call(&mut self, call: &FunctionCall) {
        let is_new = !call.call_id.is_empty()
            && !call.name.is_empty()
            && !self.summary.has_call(&call.call_id);
        if is_new {
            self.push(json!({
                "type": "response.output_item.added",
                "output_index": self.place(),
                "item": {
                    "id": call.call_id,
                    "call_id": call.call_id,
                    "name": call.name,
                    "arguments": "",
                    "type": "function_call",
                    "status": "in_progress",
                },
            }));
            self.newest_call = Some(call.call_id.clone());
        }
        let Some(arguments) = call
            .arguments
            .as_ref()
            .filter(|arguments| !arguments.is_empty())
        else {
            return;
        };
        // A later part of a call can come without its id.
        let id = if call.call_id.is_empty() {
            self.newest_call.clone()
        } else {
            Some(call.call_id.clone()).filter(|id| self.summary.has_call(id))
        };
        let Some(id) = id else {
            tracing::warn!("a part of a call came before its call and is not shown");
            return;
        };
        let delta = match arguments {
            Arguments::Text(text) => text.clone(),
            Arguments::Map(map) => Value::Object(map.clone()).to_string(),
        };
        self.push(json!({
            "type": "response.function_call_arguments.delta",
            "delta": delta,
            "item_id": id,
            "output_index": self.place(),
        }));
    }

    fn push_result(&mut self, result: &FunctionResult) {
        let call_id = if result.call_id.is_empty() {
            short_id("call_", 8)
        } else {
            result.call_id.clone()
        };
        let output = match &result.result {
            Some(Value::String(text)) => text.clone(),
            Some(other) => one_text(other).unwrap_or_else(|| other.to_string()),
            None => String::new(),
        };
        let status = if result.exception.is_some() {
            "incomplete"
        } else {
            "completed"
        };
        self.push(json!({
            "type": "response.function_result.complete",
            "call_id": call_id,
            "output": output,
            "status": status,
            "item_id": short_id("item_", 8),
            "output_index": self.place(),
            "timestamp": timestamp(),
        }));
    }

    fn push_media(&mut self, media: &MediaContent, is_data: bool) {
        let kind = media.media_type.as_deref();
        let kind = kind.unwrap_or(if is_data {
            "application/octet-stream"
        } else {
            "text/plain"
        });
        let id = short_id("item_", 16);
        let item = if kind.starts_with("image/") {
            json!({ "id": id, "type": "output_image", "image_url": media.uri, "mime_type": kind, "alt_text": null })
        } else if FILES.contains(&kind) {
            let ending = kind.rsplit('/').next().unwrap_or_default();
            let ending = if ending == "mpeg" { "mp3" } else { ending };
            let last = path_of(&media.uri).rsplit('/').next();
            let last = last.filter(|name| !name.is_empty()).map(str::to_owned);
            let name = media.name.clone().or(last);
            json!({
                "id": id,
                "type": "output_file",
                "filename": name.unwrap_or_else(|| format!("output.{ending}")),
                "file_url": media.uri,
                "file_data": null,
                "mime_type": kind,
            })
        } else if is_data {
            json!({ "id": id, "type": "output_data", "data": media.uri, "mime_type": kind, "description": null })
        } else {
            let data = json!({
                "content_type": "uri",
                "uri": media.uri,
                "mime_type": kind,
                "timestamp": timestamp(),
            });
            self.push_trace(&data, None);
            return;
        };
        self.push(json!({ "type": "response.output_item.added", "item": item, "output_index": self.place() }));
    }

    fn push_question(&mut self, content: &Content, request: &ApprovalRequest) {
        // An argument that the program sets has a note here, and not the value of the model.
        let shown = content.shown_call();
        let call = show_call(shown.as_deref().unwrap_or(&request.function_call));
        let mut event = json!({
            "type": "response.function_approval.requested",
            "request_id": request.id,
            "function_call": call,
            "item_id": self.item_id,
            "output_index": self.place(),
        });
        let facts = &content.additional_properties;
        if facts
            .get("policy_violation")
            .is_some_and(|value| *value == true || value.is_object())
        {
            let reason = facts.get("reason").and_then(Value::as_str);
            event.set(
                "policy_violation",
                json!({
                    "reason": reason.unwrap_or("Policy violation detected"),
                    "violation_type": facts.get("violation_type"),
                    "context_label": facts.get("context_label"),
                }),
            );
        }
        self.push(event);
    }
}

/// The call of a question for the screen: a function of the program, or a tool of a server.
fn show_call(call: &Content) -> Value {
    match &call.kind {
        ContentKind::FunctionCall(call) => json!({
            "id": call.call_id,
            "occurrence_id": call.id,
            "name": call.name,
            "arguments": call.arguments_map(),
        }),
        ContentKind::McpCall(call) => json!({
            "id": call.call_id,
            "occurrence_id": null,
            "name": call.tool_name,
            "server_name": call.server_name,
            "arguments": call.arguments.as_ref().map_or_default(Arguments::to_map),
        }),
        _ => json!({ "id": "", "occurrence_id": null, "name": "", "arguments": {} }),
    }
}

/// The text of a list with only one text in it, as a tool of a server gives it.
fn one_text(value: &Value) -> Option<String> {
    let [only] = value.as_array()?.as_slice() else {
        return None;
    };
    let text = only
        .at("text")
        .as_str()
        .filter(|_| only.at("type") == "text");
    text.map(str::to_owned)
}
