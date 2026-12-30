//! The last step of an answer: contents that belong together become one, and the marks of the stream go away.

use std::collections::HashMap;
use std::mem::{discriminant, take};

use serde_json::Value;

use crate::content::{
    ApprovalResponse, CodeInterpreterCall, CodeInterpreterResult, ComputerResult, Content,
    ContentKind, FunctionResult, ImageGenerationResult, SearchResult, ShellResult, ToolOutput,
};
use crate::{Message, Result, get_property};

use super::runs;

/// Finishes the messages of an answer.
pub(super) fn finish(messages: &mut Vec<Message>) -> Result<()> {
    for message in &mut *messages {
        let contents = runs::coalesce(take(&mut message.contents));
        message.contents = join_code(contents)?;
    }
    join_occurrences(messages)?;
    messages.retain(|message| !message.contents.is_empty());
    let contents = messages
        .iter_mut()
        .flat_map(|message| &mut message.contents);
    contents.for_each(clear_merge_mode);
    Ok(())
}

/// Joins the parts of one code interpreter call, also when other parts are between them.
fn join_code(contents: Vec<Content>) -> Result<Vec<Content>> {
    let mut joined = Vec::with_capacity(contents.len());
    let mut places = HashMap::new();
    for mut content in contents {
        if let Some(id) = code_id(&content) {
            let key = (discriminant(&content.kind), id.to_owned());
            if let Some(first) = places.get(&key).and_then(|place| joined.get_mut(*place)) {
                Content::join(first, content)?;
                continue;
            }
            places.insert(key, joined.len());
            content.raw.clear();
        }
        joined.push(content);
    }
    Ok(joined)
}

/// The id of the call, or else the id of the item at the provider.
fn code_id(content: &Content) -> Option<&str> {
    let (ContentKind::CodeInterpreterCall(CodeInterpreterCall { call_id, .. })
    | ContentKind::CodeInterpreterResult(CodeInterpreterResult { call_id, .. })) = &content.kind
    else {
        return None;
    };
    let call_id = call_id.as_deref().filter(|id| !id.is_empty());
    let properties = &content.additional_properties;
    let item_id = || {
        let named = get_property(properties, "openai", "item_id");
        named.or_else(|| properties.get("item_id"))?.as_str()
    };
    call_id.or_else(item_id).filter(|id| !id.is_empty())
}

/// Joins function calls with the same framework id, in all messages. The first one keeps its place.
fn join_occurrences(messages: &mut [Message]) -> Result<()> {
    let mut places: HashMap<String, (usize, usize)> = HashMap::new();
    for number in 0..messages.len() {
        let contents = messages
            .get_mut(number)
            .map(|message| take(&mut message.contents));
        for content in contents.into_iter().flatten() {
            let id = content.as_function_call().and_then(|call| call.id.as_ref());
            let place = id.and_then(|id| places.get(id)).copied();
            let first = place
                .and_then(|(message, place)| messages.get_mut(message)?.contents.get_mut(place));
            if let Some(first) = first {
                first.join(content)?;
            } else if let Some(message) = messages.get_mut(number) {
                if let Some(id) = id {
                    places.insert(id.clone(), (number, message.contents.len()));
                }
                message.contents.push(content);
            }
        }
    }
    Ok(())
}

fn clear_merge_mode(content: &mut Content) {
    content.merge_mode = None;
    match &mut content.kind {
        ContentKind::FunctionResult(FunctionResult {
            items: Some(items), ..
        })
        | ContentKind::SearchResult(SearchResult {
            items: Some(items), ..
        })
        | ContentKind::CodeInterpreterCall(CodeInterpreterCall {
            inputs: Some(items),
            ..
        })
        | ContentKind::CodeInterpreterResult(CodeInterpreterResult {
            outputs: Some(items),
            ..
        })
        | ContentKind::ShellResult(ShellResult {
            outputs: Some(items),
            ..
        }) => {
            items.iter_mut().for_each(clear_merge_mode);
        }
        ContentKind::ImageGenerationResult(ImageGenerationResult {
            outputs: Some(output),
            ..
        }) => {
            clear_output(output);
        }
        ContentKind::ApprovalRequest(request) => clear_merge_mode(&mut request.function_call),
        ContentKind::ApprovalResponse(ApprovalResponse {
            function_call: Some(nested),
            ..
        })
        | ContentKind::ComputerResult(ComputerResult {
            screenshot: Some(nested),
            ..
        }) => {
            clear_merge_mode(nested);
        }
        _ => {}
    }
}

fn clear_output(output: &mut ToolOutput) {
    match output {
        ToolOutput::Content(content) => clear_merge_mode(content),
        ToolOutput::List(items) => items.iter_mut().for_each(clear_output),
        ToolOutput::Json(_) => {}
    }
}

impl Content {
    /// What kind of output of the model this is, for example a refusal. The place in the namespace `core` counts first.
    pub(crate) fn output_kind(&self) -> Option<&Value> {
        let named = get_property(&self.additional_properties, "core", "model_output_kind");
        let kind = named.or_else(|| self.additional_properties.get("model_output_kind"));
        kind.filter(|kind| !kind.is_null())
    }
}
