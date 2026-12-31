//! An item in the form of the service.

use agent_framework_core::types::{Arguments, Content, FunctionResult, JsonMap, Message, Role};
use agent_framework_evaluation::{ConversationSplitter, EvalItem};
use serde_json::{Value, json};

/// One row of the data of a run. The split of the item goes before the one of the evaluator.
pub(super) fn row(item: &EvalItem, split: &dyn ConversationSplitter) -> JsonMap {
    let split = item.split.as_deref().unwrap_or(split);
    let (question, answer) = item.split_with(split);
    let mut row = JsonMap::new();
    let mut set = |key: &str, value: Value| row.insert(key.to_owned(), value);
    set("query", texts(question, &Role::USER).into());
    set("response", texts(answer, &Role::ASSISTANT).into());
    set("query_messages", messages(question).into());
    set("response_messages", messages(answer).into());
    if !item.tools.is_empty() {
        let tools = item.tools.iter().map(|tool| {
            let spec = tool.spec();
            json!({
                "name": spec.name,
                "description": spec.description,
                "parameters": &*spec.parameters,
            })
        });
        set("tool_definitions", tools.collect());
    }
    if let Some(context) = item.context.as_deref().filter(|text| !text.is_empty()) {
        set("context", context.into());
    }
    if let Some(output) = item.expected_output.as_deref() {
        set("ground_truth", output.into());
    }
    row
}

fn texts(messages: &[Message], role: &Role) -> String {
    let texts = messages.iter().filter(|message| message.role == *role);
    let texts = texts.map(Message::text).filter(|text| !text.is_empty());
    let joined = texts.collect::<Vec<_>>().join(" ");
    joined.trim().to_owned()
}

fn messages(messages: &[Message]) -> Vec<Value> {
    messages.iter().flat_map(message).collect()
}

/// One message, or one for each result of a tool: the service wants each result alone.
fn message(message: &Message) -> Vec<Value> {
    let results = message
        .contents
        .iter()
        .filter_map(Content::as_function_result);
    let results: Vec<_> = results.map(tool_message).collect();
    if !results.is_empty() {
        return results;
    }
    let mut parts: Vec<_> = message.contents.iter().filter_map(part).collect();
    if parts.is_empty() {
        parts.push(json!({"type": "text", "text": ""}));
    }
    vec![json!({"role": message.role.as_str(), "content": parts})]
}

fn tool_message(result: &FunctionResult) -> Value {
    let value = match &result.result {
        None => "".into(),
        // A tool often gives JSON as a text. The evaluators read it better as JSON.
        Some(Value::String(text)) => {
            serde_json::from_str(text).unwrap_or_else(|_| text.as_str().into())
        }
        Some(value) => value.clone(),
    };
    json!({
        "role": "tool",
        "tool_call_id": result.call_id,
        "content": [{"type": "tool_result", "tool_result": value}],
    })
}

fn part(content: &Content) -> Option<Value> {
    if let Some(text) = content.as_text() {
        return (!text.is_empty()).then(|| json!({"type": "text", "text": text}));
    }
    if let Some(call) = content.as_function_call() {
        let arguments = match &call.arguments {
            Some(Arguments::Map(map)) => map.clone().into(),
            Some(Arguments::Text(text)) if !text.trim().is_empty() => serde_json::from_str(text)
                .unwrap_or_else(|_| json!({"_raw_arguments": "[unparseable]"})),
            _ => json!({}),
        };
        return Some(json!({
            "type": "tool_call",
            "tool_call_id": call.call_id,
            "name": call.name,
            "arguments": arguments,
        }));
    }
    let media = content.as_media().filter(|media| !media.uri.is_empty())?;
    // Without a type it can be an image, and the service finds it out.
    if media.media_type.is_none() {
        return Some(json!({"type": "input_image", "image_url": media.uri}));
    }
    if content
        .has_top_level_media_type("image")
        .unwrap_or_default()
    {
        let image = json!({"type": "input_image", "image_url": media.uri, "detail": "auto"});
        return Some(image);
    }
    tracing::warn!(
        media_type = media.media_type,
        "an evaluator of Foundry reads only texts and images, so a file is left out"
    );
    None
}
