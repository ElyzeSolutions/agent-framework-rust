//! Inputs become contents of Gemini.

use agent_framework_core::embedding::EmbeddingOptions;
use agent_framework_core::types::{Content, ContentKind, JsonMap, OtherContent, Result};
use serde_json::{Value, json};

use super::wrong;
use crate::request::media;

/// The type of an input with several parts.
const TOGETHER: &str = "gemini_content";

/// What the vector of a text is for. Give it as the option `task_type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TaskType {
    /// A document that a search can find. It can have the option `title`.
    RetrievalDocument,
    /// The words of a search.
    RetrievalQuery,
    /// A question whose answer is in a document.
    QuestionAnswering,
    /// A statement that a document can prove.
    FactVerification,
    /// A search for code.
    CodeRetrievalQuery,
    /// A text that gets a class.
    Classification,
    /// A text that goes into a group of similar ones.
    Clustering,
    /// A text that is compared with another one.
    SemanticSimilarity,
}

impl TaskType {
    const ALL: [Self; 8] = [
        Self::RetrievalDocument,
        Self::RetrievalQuery,
        Self::QuestionAnswering,
        Self::FactVerification,
        Self::CodeRetrievalQuery,
        Self::Classification,
        Self::Clustering,
        Self::SemanticSimilarity,
    ];

    /// The name that Google uses.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.names().0
    }

    /// The name, and the words before a text.
    fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::RetrievalDocument => ("RETRIEVAL_DOCUMENT", ""),
            Self::RetrievalQuery => ("RETRIEVAL_QUERY", "search result"),
            Self::QuestionAnswering => ("QUESTION_ANSWERING", "question answering"),
            Self::FactVerification => ("FACT_VERIFICATION", "fact checking"),
            Self::CodeRetrievalQuery => ("CODE_RETRIEVAL_QUERY", "code retrieval"),
            Self::Classification => ("CLASSIFICATION", "classification"),
            Self::Clustering => ("CLUSTERING", "clustering"),
            Self::SemanticSimilarity => ("SEMANTIC_SIMILARITY", "sentence similarity"),
        }
    }

    /// This model has no field for the purpose. It reads it from the start of the text.
    fn prepare(self, text: &str, title: Option<&str>) -> String {
        match self {
            Self::RetrievalDocument => {
                format!("title: {} | text: {text}", title.unwrap_or("none"))
            }
            _ => format!("task: {} | query: {text}", self.names().1),
        }
    }
}

impl From<TaskType> for Value {
    fn from(task: TaskType) -> Self {
        task.as_str().into()
    }
}

/// Makes one input of several contents: one vector stands for all of them, for example for a picture and its caption.
///
/// Such an input has no `task_type`. The text goes to the model as it is.
///
/// # Errors
///
/// A content is not a text or a file, or there is no file.
pub fn together(contents: impl IntoIterator<Item = Content>) -> Result<Content> {
    let mut has_file = false;
    let mut parts = Vec::new();
    for (index, content) in contents.into_iter().enumerate() {
        let part = match &content.kind {
            ContentKind::Text(text) => Some(json!({"text": text.text})),
            ContentKind::Data(file) | ContentKind::Uri(file) => {
                has_file = true;
                media::write(&content, file)
            }
            _ => None,
        };
        parts.push(part.ok_or_else(|| unsupported(index, &content))?);
    }
    if !has_file {
        return Err(wrong(
            "Multimodal input requires a media part; pass text as str with task_type.",
        ));
    }
    let fields = JsonMap::from_iter([("parts".to_owned(), parts.into())]);
    let type_name = TOGETHER.to_owned();
    Ok(OtherContent { type_name, fields }.into())
}

/// Checks the options and writes the inputs.
pub(super) fn write(inputs: &[Content], options: &EmbeddingOptions) -> Result<Vec<Value>> {
    if options.dimensions == Some(0) {
        return Err(wrong("dimensions must be a positive integer"));
    }
    let option = |name| {
        let value = options.additional_properties.get(name);
        value.filter(|value| !value.is_null())
    };
    let task = option("task_type").map(task_of).transpose()?;
    let title = match option("title") {
        None => None,
        Some(Value::String(title)) if !title.trim().is_empty() => Some(title.as_str()),
        Some(_) => return Err(wrong("title must be a non-empty string")),
    };
    if title.is_some() && task != Some(TaskType::RetrievalDocument) {
        return Err(wrong("title requires task_type='RETRIEVAL_DOCUMENT'"));
    }
    let mut has_text = false;
    let mut contents = Vec::with_capacity(inputs.len());
    for (index, input) in inputs.iter().enumerate() {
        let parts = match &input.kind {
            ContentKind::Text(text) => {
                has_text = true;
                let task =
                    task.ok_or_else(|| wrong("task_type is required for text embeddings."))?;
                json!([{"text": task.prepare(&text.text, title)}])
            }
            ContentKind::Data(file) | ContentKind::Uri(file) => {
                let part = media::write(input, file);
                json!([part.ok_or_else(|| unsupported(index, input))?])
            }
            ContentKind::Other(other) if other.type_name == TOGETHER => {
                let parts = other.fields.get("parts").cloned();
                parts.unwrap_or_default()
            }
            _ => return Err(unsupported(index, input)),
        };
        contents.push(json!({"parts": parts}));
    }
    if !has_text && task.is_some() {
        return Err(wrong(
            "task_type is for text strings; omit it when embedding only multimodal content.",
        ));
    }
    Ok(contents)
}

fn task_of(name: &Value) -> Result<TaskType> {
    let known = TaskType::ALL.into_iter().find(|task| name == task.as_str());
    known.ok_or_else(|| wrong(&format!("Unsupported Gemini embedding task_type: {name}.")))
}

fn unsupported(index: usize, input: &Content) -> agent_framework_core::types::Error {
    let name = input.type_name();
    wrong(&format!(
        "Unsupported embedding input at index {index}: {name}."
    ))
}
