//! Makes contents for the model from a result of the server.

mod blocks;
mod budget;
mod citations;
mod failed;
mod host;
mod limit;
mod prompt;

use agent_framework_core::types::{Content, JsonMap};
use serde_json::Value;

pub(crate) use blocks::message_contents;
pub(crate) use budget::Budget;
pub use failed::FailedResult;
pub use host::{HOST_PAYLOAD, SECURITY_META};
pub(crate) use host::{label_of, size_within, take_host_properties};
pub(crate) use limit::limit_text;
pub use prompt::prompt_text;

/// Which part of a result the model gets when it has contents and structured content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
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

/// The most contents of one result. A block of the protocol can be two bytes long, and a content needs much more memory.
const MAX_BLOCKS: usize = 10_000;

/// The most bytes of all copies of `_meta` in one result.
const MAX_META_BYTES: usize = 16 * 1024 * 1024;

/// The contents for the model.
///
/// Each content has the `_meta` of the result. When these copies are too large together, only the first content has it. After 10 000
/// blocks the rest is left out, with a note.
#[must_use]
pub fn tool_contents(result: &JsonMap, mode: ResultContent) -> Vec<Content> {
    let all = blocks_of(result);
    let blocks = all.get(..MAX_BLOCKS).unwrap_or(all);
    // Only what the mode needs: a file is large, and its check costs time.
    let contents = || contents_of(all);
    let structured = || match result.get("structuredContent") {
        None | Some(Value::Null) => None,
        Some(value) => Some(Content::text(value.to_string())),
    };
    let mut selected = match mode {
        ResultContent::StructuredOnly => structured()
            .map(|structured| citations::on_structured(result, blocks, structured))
            .into_iter()
            .collect(),
        ResultContent::Both => contents().into_iter().chain(structured()).collect(),
        ResultContent::ContentFirst if blocks.is_empty() => structured().into_iter().collect(),
        ResultContent::ContentOnly | ResultContent::ContentFirst => contents(),
        ResultContent::StructuredFirst => {
            citations::structured_first(result, blocks, contents, structured())
        }
    };
    if selected.is_empty() {
        selected.push(Content::text("null"));
    }
    let meta = result.get("_meta").and_then(Value::as_object);
    if let Some(meta) = meta.filter(|meta| !meta.is_empty()) {
        let share = MAX_META_BYTES / selected.len();
        let is_small = selected.len() == 1 || size_within(meta, share).is_some();
        let marked = if is_small { selected.len() } else { 1 };
        for content in selected.iter_mut().take(marked) {
            let properties = &mut content.additional_properties;
            properties.insert("_meta".into(), Value::Object(meta.clone()));
        }
    }
    selected
}

/// One content for each block, and a note when there are too many.
fn contents_of(all: &[Value]) -> Vec<Content> {
    let blocks = all.get(..MAX_BLOCKS).unwrap_or(all);
    let mut contents: Vec<Content> = blocks.iter().map(blocks::result_content).collect();
    if all.len() > blocks.len() {
        let missing = all.len() - blocks.len();
        contents.push(Content::text(format!(
            "[The result has too many parts. The last {missing} parts are missing. Ask for a smaller part.]"
        )));
    }
    contents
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
