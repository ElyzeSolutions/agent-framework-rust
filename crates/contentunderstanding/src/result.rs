//! What the service read in a file.

use std::fmt;

use serde::de::{DeserializeOwned, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::Number;

/// The result of an analysis.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct AnalysisResult {
    /// The parts of the file. A document is one part, and a video has one part for each scene.
    #[serde(deserialize_with = "or_default")]
    pub contents: Vec<AnalyzedContent>,
    /// What the service left out, for example because of its rules for harmful content.
    #[serde(deserialize_with = "or_default")]
    pub warnings: Vec<AnalysisWarning>,
}

/// One part of a file.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct AnalyzedContent {
    /// `document` or `audioVisual`.
    pub kind: Option<String>,
    /// The name of the part in the result.
    pub path: Option<String>,
    /// The media type of the file.
    pub mime_type: Option<String>,
    /// The class that a classifier found.
    pub category: Option<String>,
    /// The text of the part.
    pub markdown: Option<String>,
    /// The fields that have a value, in the order of the service.
    #[serde(deserialize_with = "fields")]
    pub fields: Vec<(String, Plain)>,
    /// Facts about the file.
    pub metadata: Option<Plain>,
    /// The first page. Pages count from 1.
    pub start_page_number: Option<u64>,
    /// The last page.
    pub end_page_number: Option<u64>,
    /// The pages, when the analyzer says where they are.
    #[serde(deserialize_with = "or_default")]
    pub pages: Vec<Page>,
    /// The documents that a classifier found in the file.
    #[serde(deserialize_with = "or_default")]
    pub segments: Vec<Segment>,
    /// The start in a sound or a video, in milliseconds.
    pub start_time_ms: Option<u64>,
    /// The end in a sound or a video, in milliseconds.
    pub end_time_ms: Option<u64>,
}

/// A page of a document.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Page {
    /// The number of the page in the file.
    pub page_number: Option<u64>,
    /// The places of its text in the text of the document.
    #[serde(deserialize_with = "or_default")]
    pub spans: Vec<Span>,
}

/// A place in the text of a document. It counts characters, not bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Span {
    /// The first character.
    pub offset: usize,
    /// The number of characters.
    pub length: usize,
}

/// A document inside of a file with several documents.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Segment {
    /// The name of the segment in the file.
    pub segment_id: Option<String>,
    /// Its class.
    pub category: Option<String>,
    /// The place of its text.
    pub span: Option<Span>,
    /// Its first page.
    pub start_page_number: Option<u64>,
    /// Its last page.
    pub end_page_number: Option<u64>,
}

/// Something that the service left out or could not do.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct AnalysisWarning {
    /// The name of the problem.
    pub code: Option<String>,
    /// The problem in words.
    pub message: Option<String>,
    /// The part of the result with the problem.
    pub target: Option<String>,
}

/// A value of JSON that keeps the order of its keys. The order of the service is the order in the document.
#[derive(Debug, Clone, PartialEq)]
pub enum Plain {
    /// Nothing.
    Null,
    /// Yes or no.
    Bool(bool),
    /// A number.
    Number(Number),
    /// A text.
    Text(String),
    /// A list.
    List(Vec<Self>),
    /// Names with values.
    Map(Vec<(String, Self)>),
}

impl Plain {
    /// The text, when it is one.
    #[must_use]
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            _ => None,
        }
    }

    /// The value of a field without its place and its confidence. A field without a value gives nothing.
    fn of_field(field: Self) -> Option<Self> {
        let Self::Map(entries) = field else {
            return None;
        };
        let is_type = |(name, _): &&(String, Self)| name == "type";
        let kind = entries.iter().find(is_type)?.1.as_text()?.to_owned();
        // The value of a `string` is in `valueString`.
        let is_value = |name: &str| {
            let name = name.strip_prefix("value");
            name.is_some_and(|name| name.eq_ignore_ascii_case(&kind))
        };
        let (_, value) = entries.into_iter().find(|(name, _)| is_value(name))?;
        match value {
            Self::Null => None,
            Self::Map(entries) if kind == "object" => {
                (!entries.is_empty()).then(|| Self::Map(of_fields(entries)))
            }
            Self::List(items) if kind == "array" => {
                let items: Vec<_> = items.into_iter().filter_map(Self::of_field).collect();
                (!items.is_empty()).then_some(Self::List(items))
            }
            value => Some(value),
        }
    }
}

fn of_fields(entries: Vec<(String, Plain)>) -> Vec<(String, Plain)> {
    let value = |(name, field)| Some((name, Plain::of_field(field)?));
    entries.into_iter().filter_map(value).collect()
}

fn fields<'de, D: Deserializer<'de>>(input: D) -> Result<Vec<(String, Plain)>, D::Error> {
    Ok(match Plain::deserialize(input)? {
        Plain::Map(entries) => of_fields(entries),
        _ => Vec::new(),
    })
}

/// `null` is the same as a missing value.
fn or_default<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(
    input: D,
) -> Result<T, D::Error> {
    Ok(Option::deserialize(input)?.unwrap_or_default())
}

impl<'de> Deserialize<'de> for Plain {
    fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        input.deserialize_any(PlainVisitor)
    }
}

struct PlainVisitor;

impl<'de> Visitor<'de> for PlainVisitor {
    type Value = Plain;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a value of JSON")
    }

    fn visit_unit<E>(self) -> Result<Plain, E> {
        Ok(Plain::Null)
    }

    fn visit_bool<E>(self, value: bool) -> Result<Plain, E> {
        Ok(Plain::Bool(value))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Plain, E> {
        Ok(Plain::Number(value.into()))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Plain, E> {
        Ok(Plain::Number(value.into()))
    }

    fn visit_f64<E>(self, value: f64) -> Result<Plain, E> {
        Ok(Number::from_f64(value).map_or(Plain::Null, Plain::Number))
    }

    fn visit_str<E>(self, value: &str) -> Result<Plain, E> {
        Ok(Plain::Text(value.to_owned()))
    }

    fn visit_string<E>(self, value: String) -> Result<Plain, E> {
        Ok(Plain::Text(value))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Plain, A::Error> {
        let mut list = Vec::new();
        while let Some(item) = items.next_element()? {
            list.push(item);
        }
        Ok(Plain::List(list))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut entries: A) -> Result<Plain, A::Error> {
        let mut map = Vec::new();
        while let Some(entry) = entries.next_entry()? {
            map.push(entry);
        }
        Ok(Plain::Map(map))
    }
}
