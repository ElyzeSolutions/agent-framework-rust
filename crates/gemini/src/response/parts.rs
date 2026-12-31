//! One part of a candidate becomes contents.

use std::sync::Arc;

use agent_framework_core::types::{
    Content, FunctionCall, JsonMap, MergeMode, Raw, ReasoningContent, ToolOutput,
};
use base64::Engine as _;
use base64::alphabet;
use base64::engine::general_purpose::STANDARD;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use serde_json::Value;

use super::GeminiPart;
use crate::signatures::Signatures;

/// The JSON of Google writes bytes in either alphabet, with padding or without it.
const STANDARD_FORM: GeneralPurpose = lenient(&alphabet::STANDARD);
const URL_FORM: GeneralPurpose = lenient(&alphabet::URL_SAFE);

const fn lenient(alphabet: &alphabet::Alphabet) -> GeneralPurpose {
    let config = GeneralPurposeConfig::new()
        .with_decode_allow_trailing_bits(true)
        .with_decode_padding_mode(DecodePaddingMode::Indifferent);
    GeneralPurpose::new(alphabet, config)
}

/// An id for a call that came without one.
pub(crate) fn generated_id() -> String {
    format!("tool-call-{}", uuid::Uuid::new_v4().simple())
}

/// Bytes in base64 as every reader understands them. `None` when this is no base64.
pub(crate) fn normal_base64(text: &str) -> Option<String> {
    let bytes = STANDARD_FORM
        .decode(text)
        .or_else(|_| URL_FORM.decode(text));
    bytes.ok().map(|bytes| STANDARD.encode(bytes))
}

/// Reads the parts of one answer or of one event.
pub(super) struct Parts<'a> {
    pub(super) signatures: &'a Signatures,
    pub(super) streamed: bool,
}

impl Parts<'_> {
    pub(super) fn read(&self, part: &Value, contents: &mut Vec<Content>) {
        let Some(fields) = part.as_object() else {
            return;
        };
        let raw = || Raw::new(GeminiPart(Arc::new(fields.clone())));
        let before = contents.len();
        self.add(part, fields, contents);
        // A signature is a content of its own, so only the last content is the part itself.
        if contents.len() > before
            && let Some(content) = contents.last_mut()
        {
            content.raw = raw();
        }
    }

    fn add(&self, part: &Value, fields: &JsonMap, contents: &mut Vec<Content>) {
        let get = |name: &str| fields.get(name).filter(|value| !value.is_null());
        let inner = |name: &str| get(name).filter(|value| value.is_object());
        let words = get("text").and_then(Value::as_str);
        if get("thought").and_then(Value::as_bool) == Some(true) {
            if let Some(words) = words.filter(|words| !words.is_empty()) {
                contents.push(self.joined(Content::reasoning(words)));
            }
        } else if let Some(words) = words {
            contents.push(self.joined(Content::text(words)));
        } else if let Some(call) = inner("toolCall") {
            let name = super::text(call, "toolType").unwrap_or("tool_call");
            contents.push(self.call(FunctionCall {
                informational_only: true,
                hosted: true,
                ..FunctionCall::new(id_of(call), name, arguments(call))
            }));
        } else if let Some(answer) = inner("toolResponse").or_else(|| inner("functionResponse")) {
            contents.push(result(answer));
        } else if let Some(call) = inner("functionCall") {
            let id = id_of(call);
            let signature = super::text(part, "thoughtSignature").and_then(normal_base64);
            if let Some(signature) = signature {
                self.signatures.remember(&id, &signature);
                let carrier = ReasoningContent {
                    protected_data: Some(signature),
                    ..ReasoningContent::default()
                };
                contents.push(self.joined(carrier.into()));
            }
            let name = super::text(call, "name").unwrap_or_default();
            contents.push(self.call(FunctionCall::new(id, name, arguments(call))));
        } else if let Some(code) = inner("executableCode") {
            let code = super::text(code, "code");
            contents.extend(code.map(|code| self.joined(Content::text(code))));
        } else if let Some(end) = inner("codeExecutionResult") {
            let output = super::text(end, "output");
            contents.extend(output.map(|output| self.joined(Content::text(output))));
        } else if let Some(file) = inner("inlineData").or_else(|| inner("fileData")) {
            contents.extend(media(file));
        } else {
            tracing::debug!("a part of an unknown type from Gemini is left out");
        }
    }

    fn joined(&self, content: Content) -> Content {
        if self.streamed {
            content.with_merge_mode(MergeMode::Append)
        } else {
            content
        }
    }

    /// Gemini sends a call in one piece. The same call again is a newer form of it, not a longer one.
    fn call(&self, call: FunctionCall) -> Content {
        let call = Content::from(call);
        if self.streamed {
            call.with_merge_mode(MergeMode::Replace)
        } else {
            call
        }
    }
}

fn id_of(call: &Value) -> String {
    let id = super::text(call, "id").map(str::to_owned);
    id.unwrap_or_else(|| {
        tracing::debug!("a call without an id gets one");
        generated_id()
    })
}

fn arguments(call: &Value) -> JsonMap {
    let arguments = call.get("args").and_then(Value::as_object);
    arguments.cloned().unwrap_or_default()
}

fn result(answer: &Value) -> Content {
    let value = answer.get("response").filter(|value| !value.is_null());
    let output = value.map_or(ToolOutput::List(Vec::new()), |value| value.clone().into());
    Content::function_result(id_of(answer), output)
}

/// An image or a sound of the model, in the answer or at an address.
fn media(file: &Value) -> Option<Content> {
    let media_type = super::text(file, "mimeType");
    if let Some(uri) = super::text(file, "fileUri") {
        return Content::uri(uri, media_type).ok();
    }
    let data = super::text(file, "data").and_then(normal_base64)?;
    let media_type = media_type.unwrap_or("application/octet-stream");
    Content::uri(format!("data:{media_type};base64,{data}"), Some(media_type)).ok()
}
