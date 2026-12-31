//! The model uses a computer: its actions, and the screenshots that came back.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use agent_framework_core::types::{
    ComputerCall, ComputerResult, Content, ContentKind, Error, ErrorKind, Result, SafetyCheck,
};
use serde_json::Value;

use super::errors::unreadable;
use super::json::{Fields, Props, raw};

fn invalid(message: &str) -> Error {
    Error::new(ErrorKind::ChatClientInvalidRequest, message)
}

pub(super) fn computer_call(item: &Arc<Value>) -> Result<Content> {
    // The first version of the tool had one action and no list.
    let single = item
        .field("action")
        .filter(|_| item.field("actions").is_none());
    let actions = match single {
        Some(action) => vec![action.clone()],
        None => item.list("actions").to_vec(),
    };
    if actions.is_empty() {
        return Err(invalid("Computer call is missing its ordered actions."));
    }
    if !actions.iter().all(Value::is_object) {
        return Err(invalid("Computer call actions must be objects."));
    }
    let (Some(id), Some(call_id)) = (item.name("id"), item.name("call_id")) else {
        return Err(invalid("Computer call is missing its item id or call_id."));
    };
    let mut call = Content::from(ComputerCall {
        call_id,
        status: item.status(),
        actions,
        pending_safety_checks: safety_checks(item.field("pending_safety_checks"))?,
        id,
        ..ComputerCall::default()
    });
    let format = single.map(|_| "single");
    call.additional_properties = Props::default()
        .both("computer_action_format", format)
        .build();
    call.raw = raw(item);
    Ok(call)
}

pub(super) fn computer_result(item: &Arc<Value>) -> Result<Content> {
    let output = item
        .field("output")
        .filter(|output| output.kind() == "computer_screenshot")
        .ok_or_else(|| invalid("Computer call output must contain a computer screenshot."))?;
    let file_id = output.filled("file_id");
    let mut props = Props::default()
        .ours("image_detail", output.field("detail").cloned())
        .flat("detail", output.field("detail").cloned());
    let mut screenshot = if let Some(address) = output.filled("image_url") {
        props = props.flat("file_id", file_id);
        let mut image = Content::uri(address, None).map_err(unreadable)?;
        if let Some(media) = image.as_media_mut() {
            media.file_id = file_id.map(str::to_owned);
        }
        image
    } else if let Some(file_id) = file_id {
        Content::hosted_file(file_id)
    } else {
        let message = "Computer screenshot is missing its image URL or file ID.";
        return Err(invalid(message));
    };
    screenshot.additional_properties = props.build();
    let call_id = item
        .name("call_id")
        .ok_or_else(|| invalid("Computer call output is missing its call_id."))?;
    let mut result = Content::from(ComputerResult {
        call_id,
        status: item.status(),
        screenshot: Some(Box::new(screenshot)),
        acknowledged_safety_checks: safety_checks(item.field("acknowledged_safety_checks"))?,
        id: item.name("id"),
    });
    result.raw = raw(item);
    Ok(result)
}

fn safety_checks(list: Option<&Value>) -> Result<Option<Vec<SafetyCheck>>> {
    let Some(list) = list else {
        return Ok(None);
    };
    let list = list
        .as_array()
        .ok_or_else(|| invalid("Computer safety checks must be a list."))?;
    let text = |check: &Value, key: &str, wrong: &str| match check.field(key) {
        None => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(invalid(wrong)),
    };
    let read = |check: &Value| {
        Ok(SafetyCheck {
            id: check
                .name("id")
                .ok_or_else(|| invalid("Computer safety checks require an id."))?,
            code: text(
                check,
                "code",
                "Computer safety check code must be a string.",
            )?,
            message: text(
                check,
                "message",
                "Computer safety check message must be a string.",
            )?,
            other: check
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(name, _)| !matches!(name.as_str(), "id" | "code" | "message"))
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect(),
        })
    };
    list.iter().map(read).collect::<Result<_>>().map(Some)
}

/// A call that has its screenshot waits for nobody. Both stay in the answer.
///
/// The same `call_id` can come more than once. Then the oldest open call gets the result.
pub(super) fn close_computer_calls<'a>(contents: impl Iterator<Item = &'a mut Content>) {
    let mut open: HashMap<String, VecDeque<&'a mut Content>> = HashMap::new();
    for content in contents {
        match &content.kind {
            ContentKind::ComputerCall(call) if content.user_input_request => {
                let call_id = call.call_id.clone();
                open.entry(call_id).or_default().push_back(content);
            }
            ContentKind::ComputerResult(result)
                if result.status.as_deref().is_none_or(|it| it == "completed") =>
            {
                let call = open.get_mut(&result.call_id).and_then(VecDeque::pop_front);
                if let Some(content) = call {
                    content.user_input_request = false;
                    if let Some(call) = content.as_computer_call_mut() {
                        call.informational_only = true;
                    }
                }
            }
            _ => {}
        }
    }
}
