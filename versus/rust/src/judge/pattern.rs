//! What a rule says about a name, a place and a value.

use serde::Deserialize;
use serde_json::{Map, Value};

/// A value on one side of a difference.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "String")]
pub(super) enum Pattern {
    /// `nothing`: this side has no value.
    Nothing,
    /// `a number`.
    Number,
    /// `an object`.
    Object,
    /// `names`: a list of texts.
    Names,
    /// `sorted names`: a list of texts in the order of the alphabet.
    SortedNames,
    /// `an object with {...}`: an object that has at least these fields.
    With(Map<String, Value>),
    /// A text in JSON where each `*` stands for any letters.
    Text(String),
    /// Exactly this JSON.
    Exact(Value),
}

impl TryFrom<String> for Pattern {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        let read = |json: &str| {
            serde_json::from_str(json).map_err(|error| format!("{text:?} is no pattern: {error}"))
        };
        Ok(match text.as_str() {
            "nothing" => Self::Nothing,
            "a number" => Self::Number,
            "an object" => Self::Object,
            "names" => Self::Names,
            "sorted names" => Self::SortedNames,
            other => match other.strip_prefix("an object with ") {
                Some(fields) => match read(fields)? {
                    Value::Object(fields) => Self::With(fields),
                    _ => return Err(format!("{text:?} has no object")),
                },
                None => match read(other)? {
                    Value::String(text) if text.contains('*') => Self::Text(text),
                    value => Self::Exact(value),
                },
            },
        })
    }
}

impl Pattern {
    pub(super) fn fits(&self, value: Option<&Value>) -> bool {
        let Some(value) = value else {
            return *self == Self::Nothing;
        };
        match self {
            Self::Nothing => false,
            Self::Number => value.is_number(),
            Self::Object => value.is_object(),
            Self::Names => names(value).is_some(),
            Self::SortedNames => names(value).is_some_and(|names| names.is_sorted()),
            Self::With(fields) => fields
                .iter()
                .all(|(name, field)| value.get(name) == Some(field)),
            Self::Text(pattern) => value.as_str().is_some_and(|text| glob(pattern, text, "")),
            Self::Exact(exact) => value == exact,
        }
    }
}

fn names(value: &Value) -> Option<Vec<&str>> {
    value.as_array()?.iter().map(Value::as_str).collect()
}

/// True when the text has the form of the pattern. A `*` stands for any letters except the ones in `not`.
pub(super) fn glob(pattern: &str, text: &str, not: &str) -> bool {
    let Some((start, rest)) = pattern.split_once('*') else {
        return pattern == text;
    };
    let Some(text) = text.strip_prefix(start) else {
        return false;
    };
    let limit = text
        .find(|letter| not.contains(letter))
        .unwrap_or(text.len());
    let ends = text.char_indices().map(|(at, _)| at).chain([text.len()]);
    ends.take_while(|end| *end <= limit)
        .any(|end| glob(rest, text.get(end..).unwrap_or_default(), not))
}

/// True when the place has the form of the pattern. A `*` stands for one name or one number between the marks `.`, `[` and `]`.
pub(super) fn is_place(pattern: &str, path: &str) -> bool {
    let path = path.strip_prefix('.').unwrap_or(path);
    glob(pattern, path, ".[]")
}
