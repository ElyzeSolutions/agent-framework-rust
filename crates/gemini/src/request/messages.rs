//! Messages become contents.

use std::collections::{HashMap, VecDeque};

use agent_framework_core::types::{
    Content, ContentKind, Error, ErrorKind, FunctionCall, FunctionResult, JsonMap, Letters,
    Message, Result, Role, spaced_json,
};
use serde_json::{Value, json};

use super::media;
use crate::response::{GeminiPart, generated_id, normal_base64};
use crate::signatures::Signatures;

/// The tools that Gemini runs itself. A call of one of them can go back without its original part.
const SERVER_TOOLS: [&str; 7] = [
    "TOOL_TYPE_UNSPECIFIED",
    "GOOGLE_SEARCH_WEB",
    "GOOGLE_SEARCH_IMAGE",
    "URL_CONTEXT",
    "GOOGLE_MAPS",
    "FILE_SEARCH",
    "MEDIA_PROCESSING",
];

/// Gives the text of the system messages, and the contents of all others.
pub(super) fn write<'a>(
    messages: impl Iterator<Item = &'a Message>,
    signatures: &Signatures,
) -> Result<(Option<String>, Vec<Value>)> {
    let mut system = Vec::new();
    let mut writer = Writer {
        signatures,
        names: HashMap::new(),
        own_names: HashMap::new(),
        nameless: VecDeque::new(),
    };
    let mut contents = Vec::new();
    // The results of one turn belong into one content, also when they come in several messages.
    let mut results = Vec::new();
    let turn = |role: &str, parts: Vec<Value>| json!({"role": role, "parts": parts});
    for message in messages {
        if message.role == Role::SYSTEM {
            system.push(message.text());
            continue;
        }
        if message.role == Role::TOOL {
            let parts = message.contents.iter();
            results.extend(parts.filter_map(|content| writer.tool_result(content)));
            continue;
        }
        if !results.is_empty() {
            contents.push(turn("user", std::mem::take(&mut results)));
        }
        let parts = writer.parts(&message.contents)?;
        if parts.is_empty() {
            continue;
        }
        let is_model = message.role == Role::ASSISTANT;
        match contents
            .last_mut()
            .and_then(open_calls)
            .filter(|_| is_model)
        {
            Some(open) => open.extend(parts),
            None => contents.push(turn(if is_model { "model" } else { "user" }, parts)),
        }
    }
    if !results.is_empty() {
        contents.push(turn("user", results));
    }
    system.retain(|text| !text.is_empty());
    let system = (!system.is_empty()).then(|| system.join("\n"));
    Ok((system, contents))
}

/// The parts of a turn of the model with calls. Gemini wants all results in the turn after them, so nothing can come between. A history
/// can have one message for each call of an answer, and these messages are one turn.
fn open_calls(content: &mut Value) -> Option<&mut Vec<Value>> {
    if content.get("role")? != "model" {
        return None;
    }
    let parts = content.get_mut("parts")?.as_array_mut()?;
    let has_call = parts.iter().any(|part| part.get("functionCall").is_some());
    has_call.then_some(parts)
}

struct Writer<'a> {
    signatures: &'a Signatures,
    /// The name of the function of each call. A result needs it.
    names: HashMap<&'a str, &'a str>,
    /// The same for the framework id with the id of the call. Two calls can have the same id of the provider.
    own_names: HashMap<(&'a str, &'a str), &'a str>,
    /// The calls that came without an id, with the one that they got. Their results come in the same order.
    nameless: VecDeque<(String, &'a str)>,
}

impl<'a> Writer<'a> {
    fn parts(&mut self, contents: &'a [Content]) -> Result<Vec<Value>> {
        let mut parts = Vec::new();
        // The signature that waits for its function call.
        let mut signature = None;
        for content in contents {
            match &content.kind {
                // Reasoning itself does not go back. One without a signature is only a summary and says nothing about the next call.
                ContentKind::Reasoning(reasoning) => {
                    if let Some(text) = reasoning.protected_data.as_deref()
                        && !text.is_empty()
                    {
                        signature = normal_base64(text);
                        if signature.is_none() {
                            tracing::warn!(
                                "Ignoring malformed thought_signature on reasoning content"
                            );
                        }
                    }
                }
                ContentKind::FunctionCall(call) => {
                    let part = raw(content, "functionCall").or_else(|| raw(content, "toolCall"));
                    parts.push(self.call(call, part, signature.take())?);
                }
                ContentKind::Text(text) => {
                    signature = None;
                    parts.push(json!({"text": text.text}));
                }
                ContentKind::Data(file) | ContentKind::Uri(file) => {
                    signature = None;
                    parts.extend(media::write(content, file));
                }
                ContentKind::FunctionResult(result) => {
                    signature = None;
                    parts.extend(hosted_result(content, result));
                }
                _ => {
                    tracing::debug!(
                        content = content.type_name(),
                        "Gemini does not get this content"
                    );
                }
            }
        }
        Ok(parts)
    }

    fn call(
        &mut self,
        call: &'a FunctionCall,
        part: Option<&JsonMap>,
        signature: Option<String>,
    ) -> Result<Value> {
        let id = if call.call_id.is_empty() {
            generated_id()
        } else {
            call.call_id.clone()
        };
        if call.informational_only {
            return hosted_call(call, id, part);
        }
        let known = || self.signatures.recall(&id).map(|known| known.to_string());
        let signature = signature.or_else(known);
        if call.call_id.is_empty() {
            self.nameless.push_back((id.clone(), &call.name));
        } else if !call.name.is_empty() {
            self.names.insert(&call.call_id, &call.name);
            if let Some(own) = call.id.as_deref() {
                self.own_names.insert((own, &call.call_id), &call.name);
            }
        }
        let mut part = part
            .filter(|part| part.contains_key("functionCall"))
            .cloned();
        let part = part.get_or_insert_default();
        let inner = json!({"id": id, "name": call.name, "args": call.arguments_map()});
        part.insert("functionCall".to_owned(), inner);
        // The part of the service knows its signature better.
        if let Some(signature) = signature
            && part.get("thoughtSignature").is_none_or(Value::is_null)
        {
            part.insert("thoughtSignature".to_owned(), signature.into());
        }
        Ok(std::mem::take(part).into())
    }

    fn tool_result(&mut self, content: &'a Content) -> Option<Value> {
        let result = content.as_function_result()?;
        if let Some(part) = hosted_result(content, result) {
            return Some(part);
        }
        let call_id = result.call_id.as_str();
        let own = result.id.as_deref();
        let own = own.and_then(|own| self.own_names.get(&(own, call_id)));
        let known = own.or_else(|| self.names.get(call_id));
        let known = known.map(|name| (result.call_id.clone(), *name));
        let known = known.or_else(|| {
            let is_nameless = result.call_id.is_empty();
            is_nameless.then(|| self.nameless.pop_front()).flatten()
        });
        let Some((id, name)) = known else {
            tracing::warn!(
                "Skipping function_result: no matching function_call found for call_id='{}'",
                result.call_id
            );
            return None;
        };
        let answer = object(result.result.as_ref());
        Some(json!({"functionResponse": {"id": id, "name": name, "response": answer}}))
    }
}

/// A call of a tool of Google. It goes back as it came.
fn hosted_call(call: &FunctionCall, id: String, part: Option<&JsonMap>) -> Result<Value> {
    let arguments = Value::from(call.arguments_map());
    if let Some(part) = part
        && let Some(Value::Object(inner)) = part.get("toolCall")
    {
        let mut inner = inner.clone();
        inner.insert("id".to_owned(), id.into());
        inner.insert("args".to_owned(), arguments);
        return Ok(with(part, "toolCall", inner));
    }
    if !SERVER_TOOLS.contains(&call.name.as_str()) {
        let text = format!(
            "Gemini hosted tool-call replay requires a supported tool name, got '{}'.",
            call.name
        );
        return Err(Error::new(ErrorKind::Content, text));
    }
    Ok(json!({"toolCall": {"id": id, "toolType": call.name, "args": arguments}}))
}

/// The result of a tool of Google, when this is one.
fn hosted_result(content: &Content, result: &FunctionResult) -> Option<Value> {
    let part = raw(content, "toolResponse")?;
    let mut inner = part.get("toolResponse")?.as_object()?.clone();
    let id = if result.call_id.is_empty() {
        generated_id()
    } else {
        result.call_id.clone()
    };
    inner.insert("id".to_owned(), id.into());
    let answer = object(result.result.as_ref());
    inner.insert("response".to_owned(), answer);
    Some(with(part, "toolResponse", inner))
}

/// The newest part of the service behind a content that has this field.
fn raw<'a>(content: &'a Content, field: &str) -> Option<&'a JsonMap> {
    let parts = content.raw.all::<GeminiPart>().map(|part| part.0.as_ref());
    let has = |part: &&JsonMap| part.get(field).is_some_and(|value| !value.is_null());
    parts.filter(has).last()
}

fn with(part: &JsonMap, field: &str, value: JsonMap) -> Value {
    let mut part = part.clone();
    part.insert(field.to_owned(), value.into());
    part.into()
}

/// Gemini takes the result of a function only as an object.
fn object(result: Option<&Value>) -> Value {
    match result {
        None | Some(Value::Null) => json!({"result": ""}),
        Some(object @ Value::Object(_)) => object.clone(),
        Some(Value::String(text)) => match serde_json::from_str(text) {
            Ok(object @ Value::Object(_)) => object,
            _ => json!({"result": text}),
        },
        Some(other) => {
            json!({"result": spaced_json(other, Letters::Unicode, false)})
        }
    }
}
