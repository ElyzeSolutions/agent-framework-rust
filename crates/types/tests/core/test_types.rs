//! `packages/core/tests/core/test_types.py`

mod answer_objects;
mod chunks;
mod coalescing;
mod code_interpreter;
mod continuation;
mod instructions;
mod reasoning_joining;
mod response_updates;
mod structured;
mod text_joining;
mod update_borders;
mod usage;
mod usage_projector;

use agent_framework_types::{
    Content, ContentKind, FunctionCall, JsonMap, MediaContent, MergeMode, ReasoningContent,
};
use serde_json::Value;

/// Runs the same test for the answer of a model and the answer of an agent.
macro_rules! for_both {
    ($response:ident, $update:ident, $joiner:ident => $body:block) => {{
        {
            use agent_framework_types::{
                ChatResponse as $response, ChatResponseJoiner as $joiner,
                ChatResponseUpdate as $update,
            };
            // Not each test needs all three types.
            let _ = ($response::default, $update::default, $joiner::new);
            $body
        }
        {
            use agent_framework_types::{
                AgentResponse as $response, AgentResponseJoiner as $joiner,
                AgentResponseUpdate as $update,
            };
            // Not each test needs all three types.
            let _ = ($response::default, $update::default, $joiner::new);
            $body
        }
    }};
}
pub(crate) use for_both;

/// `first + later` of Python: a new content.
fn add(first: &Content, later: &Content) -> Content {
    let mut sum = first.clone();
    sum.join(later.clone()).unwrap();
    sum
}

/// A content with these open properties.
fn with_properties(mut content: Content, properties: &Value) -> Content {
    content.additional_properties = map(properties);
    content
}

/// A content with a raw value for each of these texts.
fn with_raw(mut content: Content, raw: &[&'static str]) -> Content {
    for value in raw {
        content.raw.append(agent_framework_types::Raw::new(*value));
    }
    content
}

fn raw_texts(content: &Content) -> Vec<&'static str> {
    content.raw.all::<&'static str>().copied().collect()
}

#[expect(clippy::unnecessary_wraps, reason = "the fields are options")]
fn some(text: &str) -> Option<String> {
    Some(text.to_owned())
}

fn map(value: &Value) -> JsonMap {
    value.as_object().unwrap().clone()
}

fn uri(address: &str) -> Content {
    let uri = address.to_owned();
    Content::new(ContentKind::Uri(MediaContent {
        uri,
        ..MediaContent::default()
    }))
}

fn data(uri: &str) -> Content {
    let uri = uri.to_owned();
    Content::new(ContentKind::Data(MediaContent {
        uri,
        ..MediaContent::default()
    }))
}

fn reasoning(id: Option<&str>, text: Option<&str>, protected_data: Option<&str>) -> Content {
    ReasoningContent {
        id: id.map(str::to_owned),
        text: text.map(str::to_owned),
        protected_data: protected_data.map(str::to_owned),
        status: None,
    }
    .into()
}

fn replacing(content: Content) -> Content {
    content.with_merge_mode(MergeMode::Replace)
}

/// The function calls in these contents.
fn calls(contents: &[Content]) -> Vec<&FunctionCall> {
    contents
        .iter()
        .filter_map(Content::as_function_call)
        .collect()
}

/// The texts of texts and of reasoning.
fn texts(contents: &[Content]) -> Vec<&str> {
    let texts = contents.iter().filter_map(|content| match &content.kind {
        ContentKind::Text(text) => Some(text.text.as_str()),
        ContentKind::Reasoning(reasoning) => reasoning.text.as_deref(),
        _ => None,
    });
    texts.collect()
}
