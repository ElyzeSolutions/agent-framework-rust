//! Writes the result of an analysis as a text for a model.
//!
//! The form is the one of `to_llm_input` in the Python library of the service: facts and fields as YAML between two lines of `---`, and
//! the text of the document below them.

mod contents;
mod pages;
mod yaml;

use agent_framework_core::types::JsonMap;
use serde::Deserialize as _;
use serde_json::Value;

use crate::result::{AnalysisResult, AnalysisWarning, AnalyzedContent, Plain};

/// The line between two parts of a file.
const NEXT_PART: &str = "\n\n*****\n\n";
/// The service sends counters of its own as a warning.
const NO_WARNING: &str = "LLMStats:";

/// What the model gets from a file. The default is both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OutputSections {
    /// The text of the document.
    pub markdown: bool,
    /// The fields that the analyzer found.
    pub fields: bool,
}

impl OutputSections {
    /// Only the text of the document.
    pub const MARKDOWN: Self = Self {
        markdown: true,
        fields: false,
    };
    /// Only the fields.
    pub const FIELDS: Self = Self {
        markdown: false,
        fields: true,
    };
}

impl Default for OutputSections {
    fn default() -> Self {
        Self {
            markdown: true,
            fields: true,
        }
    }
}

/// Writes a result as a text for a model. The metadata of the program, for example the name of the file, is at the top.
///
/// A result without a part gives an empty text.
#[must_use]
pub fn to_llm_input(
    result: &AnalysisResult,
    sections: OutputSections,
    metadata: &JsonMap,
) -> String {
    let contents = contents::parts(&result.contents);
    let scenes = contents.iter().filter(|content| is_scene(content)).count();
    let metadata = Plain::deserialize(Value::Object(metadata.clone())).unwrap_or(Plain::Null);
    let shared = Shared {
        sections,
        metadata,
        warnings: result.warnings.iter().filter_map(warning).collect(),
        has_scenes: scenes > 1,
    };
    let parts: Vec<_> = contents.iter().map(|part| shared.write(part)).collect();
    parts.join(NEXT_PART)
}

/// True when the text has more than facts and fields.
pub(crate) fn has_body(text: &str) -> bool {
    text.split(NEXT_PART)
        .any(|part| !yaml::after_front_matter(part).trim().is_empty())
}

fn is_scene(content: &AnalyzedContent) -> bool {
    content.kind.as_deref() == Some("audioVisual")
}

fn is_document(content: &AnalyzedContent) -> bool {
    content.kind.as_deref() == Some("document")
}

/// What all parts of a result have in common.
struct Shared {
    sections: OutputSections,
    metadata: Plain,
    warnings: Vec<Plain>,
    has_scenes: bool,
}

impl Shared {
    fn write(&self, content: &AnalyzedContent) -> String {
        let mut facts = Vec::new();
        let mut add = |name: &str, value: Plain| facts.push((name.to_owned(), value));
        let media_type = content.mime_type.as_deref().filter(|name| !name.is_empty());
        add("mimeType", text(media_type.unwrap_or("unknown")));
        if matches!(&self.metadata, Plain::Map(entries) if !entries.is_empty()) {
            add("customMetadata", self.metadata.clone());
        }
        if let Some(metadata) = &content.metadata {
            add("metadata", metadata.clone());
        }
        if let (true, Some(start), Some(end)) = (
            self.has_scenes && is_scene(content),
            content.start_time_ms,
            content.end_time_ms,
        ) {
            add(
                "timeRange",
                text(format!("{} – {}", clock(start), clock(end))),
            );
        }
        if let Some(category) = content.category.as_deref().filter(|name| !name.is_empty()) {
            add("category", text(category));
        }
        if let Some(pages) = pages::numbers(content) {
            add("pages", pages);
        }
        if self.sections.fields && !content.fields.is_empty() {
            add("fields", Plain::Map(content.fields.clone()));
        }
        if !self.warnings.is_empty() {
            add("warnings", Plain::List(self.warnings.clone()));
        }
        let mut out = yaml::front_matter(&facts);
        let markdown = content.markdown.as_deref().unwrap_or_default();
        if self.sections.markdown && !markdown.is_empty() {
            out.push('\n');
            if is_document(content) {
                out.push_str(&pages::with_marks(content, markdown));
            } else {
                out.push_str(markdown);
            }
        }
        out
    }
}

fn text(text: impl Into<String>) -> Plain {
    Plain::Text(text.into())
}

/// Minutes and seconds.
fn clock(milliseconds: u64) -> String {
    let seconds = milliseconds / 1_000;
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

fn warning(warning: &AnalysisWarning) -> Option<Plain> {
    let message = warning.message.as_deref();
    if message.is_some_and(|message| message.trim_start().starts_with(NO_WARNING)) {
        return None;
    }
    let entries = [
        ("code", warning.code.as_deref()),
        ("message", message),
        ("target", warning.target.as_deref()),
    ];
    let entries = entries.into_iter().filter_map(|(name, value)| {
        let value = value.filter(|value| !value.is_empty())?;
        Some((name.to_owned(), text(value)))
    });
    let entries: Vec<_> = entries.collect();
    (!entries.is_empty()).then_some(Plain::Map(entries))
}
