//! Notes on a content, for example a citation.

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::JsonMap;
use crate::shown::ShownJson;

/// What the regions of an annotation count from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum CoordinateSpace {
    /// The text of the content that has the annotation.
    Content,
    /// The source that the annotation names.
    Source,
}

/// A note on a content. It is an open JSON object; the methods read the keys that the framework knows.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Annotation(pub JsonMap);

/// The address of a source can be signed.
impl fmt::Debug for Annotation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Annotation(")?;
        let fields = self.0.iter().map(|(key, value)| (key, ShownJson(value)));
        f.debug_map().entries(fields).finish()?;
        f.write_str(")")
    }
}

impl Annotation {
    /// A citation without data.
    #[must_use]
    pub fn citation() -> Self {
        Self(JsonMap::from_iter([(
            "type".to_owned(),
            Value::from("citation"),
        )]))
    }

    /// Sets a key, for example `title`, `url`, `file_id`, `tool_name` or `snippet`.
    #[must_use]
    pub fn with(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.0.insert(key.into(), value.into());
        self
    }

    /// A key with a text.
    #[must_use]
    pub fn text(&self, key: &str) -> Option<&str> {
        self.0.get(key)?.as_str()
    }

    /// The title of the source.
    #[must_use]
    pub fn title(&self) -> Option<&str> {
        self.text("title")
    }

    /// The address of the source.
    #[must_use]
    pub fn url(&self) -> Option<&str> {
        self.text("url")
    }

    /// The parts of the text that the annotation is about, as start and end. The end is not a part of it.
    ///
    /// A region without a valid start and end is left out.
    #[must_use]
    pub fn text_spans(&self, space: CoordinateSpace) -> Vec<(u64, u64)> {
        let named = match self.0.get("annotated_regions_coordinate_space") {
            None => Some(CoordinateSpace::Content),
            Some(Value::String(name)) if name == "content" => Some(CoordinateSpace::Content),
            Some(Value::String(name)) if name == "source" => Some(CoordinateSpace::Source),
            Some(_) => None,
        };
        let regions = self.0.get("annotated_regions").and_then(Value::as_array);
        if named != Some(space) {
            return Vec::new();
        }
        let span = |region: &Value| {
            let is_text = region.get("type").and_then(Value::as_str) == Some("text_span");
            let start = region.get("start_index").and_then(Value::as_u64)?;
            let end = region.get("end_index").and_then(Value::as_u64)?;
            (is_text && end >= start).then_some((start, end))
        };
        regions.into_iter().flatten().filter_map(span).collect()
    }
}
