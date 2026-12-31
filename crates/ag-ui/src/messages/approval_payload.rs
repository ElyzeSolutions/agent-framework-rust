//! The answer of a person to an approval, in the message of a tool.

use std::collections::HashMap;

use agent_framework_core::types::{Arguments, Content, FunctionCall, JsonMap};
use serde_json::Value;

use super::inbound::{Place, RawChange, Reader};
use crate::json::{first, first_text, text_of, written_object};

/// The tool that stands for the question "is this right?" on the screen. The model never sees it.
pub(crate) const CONFIRM: &str = "confirm_changes";
/// The property of an approval response with the arguments for the state.
pub(crate) const STATE_ARGUMENTS: &str = "ag_ui_state_args";

/// What the message of the tool means.
pub(super) enum Answer {
    /// The decision about a call.
    Decision {
        response: Content,
        change: RawChange,
    },
    /// There is no such call. The payload comes back.
    NoCall(JsonMap),
}

/// Finds the call and builds the response.
pub(super) fn answer(reader: &mut Reader, tool_call_id: &str, mut payload: JsonMap) -> Answer {
    let call_id =
        named_call(reader, tool_call_id, &payload).unwrap_or_else(|| tool_call_id.to_owned());
    let Some(place) = real_call(reader, &call_id) else {
        return Answer::NoCall(payload);
    };
    // The tool runs after the answer. An old result would be a second one.
    for position in reader.results.remove(&call_id).unwrap_or_default() {
        if let Some(old) = reader.read.get_mut(position)
            && old.as_ref().is_some_and(|old| old.message.role == "tool")
        {
            *old = None;
        }
    }
    let accepted = payload.remove("accepted") == Some(Value::Bool(true));
    let Some((call, from_store)) = call_at(reader, place) else {
        return Answer::NoCall(payload);
    };
    let original = call.arguments_map();
    // Only an argument that the call has can change.
    payload.retain(|name, _| original.contains_key(name));
    let request_id = call.id.clone().unwrap_or_else(|| call_id.clone());
    if payload.is_empty() {
        let call = call.clone().into();
        return Answer::Decision {
            response: Content::approval_response(request_id, accepted, Some(call)),
            change: None,
        };
    }
    // The client wrote a part of this message now.
    *from_store = false;
    let all = with_all_steps(&original, &payload);
    let text = written_object(&payload);
    call.arguments = Some(match &call.arguments {
        Some(Arguments::Text(_)) => Arguments::Text(text.clone()),
        _ => Arguments::Map(payload),
    });
    let mut approved = FunctionCall::new(call.call_id.clone(), call.name.clone(), text);
    approved.id = Some(request_id.clone());
    let response = Content::approval_response(request_id, accepted, Some(approved.into()))
        .with_property(STATE_ARGUMENTS, all.clone());
    Answer::Decision {
        response,
        change: Some((call_id, all)),
    }
}

fn call_at<'a>(
    reader: &'a mut Reader,
    (message, part): Place,
) -> Option<(&'a mut FunctionCall, &'a mut bool)> {
    let read = reader.read.get_mut(message)?.as_mut()?;
    let call = read
        .message
        .contents
        .get_mut(part)?
        .as_function_call_mut()?;
    Some((call, &mut read.from_store))
}

fn contents_at(reader: &Reader, message: usize) -> &[Content] {
    reader
        .read
        .get(message)
        .and_then(Option::as_ref)
        .map_or(&[], |read| &read.message.contents)
}

/// The first call with this id that is not the question itself.
fn real_call(reader: &Reader, call_id: &str) -> Option<Place> {
    let places = reader.calls.get(call_id)?;
    places.iter().copied().find(|(message, part)| {
        contents_at(reader, *message)
            .get(*part)
            .and_then(Content::as_function_call)
            .is_some_and(|call| call.name != CONFIRM)
    })
}

/// The id of the call that the answer is about: from the payload, from the arguments of the question, or the only other
/// call in the message of the question.
fn named_call(reader: &Reader, tool_call_id: &str, payload: &JsonMap) -> Option<String> {
    let name = ["function_call_id"];
    if let Some(id) = first_text(payload, &name) {
        return Some(id);
    }
    for (message, part) in reader.calls.get(tool_call_id)? {
        let contents = contents_at(reader, *message);
        let call = contents.get(*part)?.as_function_call()?;
        if let Some(id) = first_text(&call.arguments_map(), &name) {
            return Some(id);
        }
        if call.name != CONFIRM {
            continue;
        }
        let mut others = contents
            .iter()
            .filter_map(Content::as_function_call)
            .filter(|call| call.name != CONFIRM);
        if let (Some(only), None) = (others.next(), others.next())
            && !only.call_id.is_empty()
        {
            return Some(only.call_id.clone());
        }
    }
    None
}

/// The arguments for the screen: all steps of the plan stay, and a step that the person took away is `disabled`.
fn with_all_steps(original: &JsonMap, changed: &JsonMap) -> JsonMap {
    let mut all = original.clone();
    all.extend(changed.clone());
    if let (Some(Value::Array(before)), Some(Value::Array(approved))) =
        (original.get("steps"), changed.get("steps"))
    {
        let status: HashMap<String, String> = approved
            .iter()
            .filter_map(Value::as_object)
            .filter_map(|step| {
                let status = first_text(step, &["status"])?;
                Some((first_text(step, &["description"])?, status))
            })
            .collect();
        let steps = before.iter().map(|step| {
            let Value::Object(step) = step else {
                return step.clone();
            };
            let description = first(step, &["description"])
                .map(text_of)
                .unwrap_or_default();
            let status = status.get(&description).map_or("disabled", String::as_str);
            let mut step = step.clone();
            step.insert("status".to_owned(), status.into());
            Value::Object(step)
        });
        all.insert("steps".to_owned(), steps.collect());
    }
    all
}
