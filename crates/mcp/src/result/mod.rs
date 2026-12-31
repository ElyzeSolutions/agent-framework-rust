//! Makes contents for the model from a result of the server.

mod blocks;
mod budget;
mod citations;
mod host;
mod limit;
mod prompt;

use agent_framework_core::types::{Content, JsonMap};
use serde_json::Value;

pub(crate) use blocks::message_contents;
pub(crate) use budget::Budget;
pub use host::{HOST_PAYLOAD, SECURITY_META};
pub(crate) use host::{label_of, size_within, take_host_properties};
pub(crate) use limit::limit_text;
pub use prompt::prompt_text;

/// Which part of a result the model gets when it has contents and structured content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ResultContent {
    /// The structured content. Text stays only when it has citations.
    #[default]
    StructuredFirst,
    /// The contents. The structured content only when there are none.
    ContentFirst,
    /// Only the contents.
    ContentOnly,
    /// Only the structured content.
    StructuredOnly,
    /// Both.
    Both,
}

/// The contents for the model.
#[must_use]
pub fn tool_contents(result: &JsonMap, mode: ResultContent) -> Vec<Content> {
    let blocks = blocks_of(result);
    let contents: Vec<Content> = blocks.iter().map(blocks::result_content).collect();
    let structured = match result.get("structuredContent") {
        None | Some(Value::Null) => None,
        Some(value) => Some(Content::text(value.to_string())),
    };
    let mut selected = match (mode, structured) {
        (ResultContent::StructuredOnly, Some(structured)) => {
            vec![citations::on_structured(result, blocks, structured)]
        }
        (ResultContent::StructuredOnly, None) => Vec::new(),
        (ResultContent::Both, structured) => contents.into_iter().chain(structured).collect(),
        (ResultContent::ContentFirst, Some(structured)) if contents.is_empty() => vec![structured],
        (ResultContent::ContentOnly | ResultContent::ContentFirst, _) => contents,
        (ResultContent::StructuredFirst, structured) => {
            citations::structured_first(result, blocks, contents, structured)
        }
    };
    if selected.is_empty() {
        selected.push(Content::text("null"));
    }
    let meta = result.get("_meta").and_then(Value::as_object);
    if let Some(meta) = meta.filter(|meta| !meta.is_empty()) {
        for content in &mut selected {
            let properties = &mut content.additional_properties;
            properties.insert("_meta".into(), Value::Object(meta.clone()));
        }
    }
    selected
}

fn blocks_of(result: &JsonMap) -> &[Value] {
    match result.get("content") {
        Some(Value::Array(blocks)) => blocks,
        _ => &[],
    }
}

/// True when the server says that the tool failed.
pub(crate) fn is_failure(result: &JsonMap) -> bool {
    result.get("isError") == Some(&Value::Bool(true))
}

/// All texts, one on each line.
pub(crate) fn joined_text(contents: &[Content]) -> String {
    let texts = contents.iter().filter_map(Content::as_text);
    texts
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}
