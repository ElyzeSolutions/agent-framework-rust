//! Finds references to hidden contents in the arguments of a call, and puts the contents in their place.

use std::collections::{BTreeMap, BTreeSet};

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use serde_json::Value;

use crate::{Label, VariableStore};

/// The most levels of references in the contents behind references.
const MAX_DEPTH: usize = 16;
/// The most references of one call.
const MAX_COUNT: usize = 100;
/// The fewest digits of a reference without brackets.
const MIN_BARE_DIGITS: usize = 8;

/// The tool that answers with an object, of which the content is only one text.
pub(crate) const QUARANTINE: &str = "quarantined_llm";

/// The arguments of a tool that came from references. A tool finds it in the values of its context.
///
/// A tool can treat these parts with more care: the model did not see them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RewrittenArguments(pub(crate) BTreeMap<String, Rewritten>);

/// The part of one argument that came from references.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rewritten {
    /// The argument is not a list. Something in it came from a reference.
    Whole,
    /// These places of the list.
    Items(BTreeSet<usize>),
}

impl RewrittenArguments {
    /// What came from references in this argument. `None`: nothing.
    #[must_use]
    pub fn get(&self, argument: &str) -> Option<&Rewritten> {
        self.0.get(argument)
    }

    /// True when no argument came from a reference.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// All arguments with a part that came from a reference.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Rewritten)> {
        self.0.iter().map(|(name, part)| (name.as_str(), part))
    }

    /// Names all places of the final arguments. A check can move a content to another place, so nobody knows the old places.
    pub(crate) fn widen(&mut self, arguments: &JsonMap, values: &JsonMap) {
        if self.is_empty() {
            return;
        }
        let names: BTreeSet<&String> = arguments.keys().chain(values.keys()).collect();
        if !self.0.keys().eq(names.iter().copied()) {
            // A check can give an argument another name too.
            self.0 = names
                .into_iter()
                .map(|name| (name.clone(), Rewritten::Whole))
                .collect();
        }
        for (name, part) in &mut self.0 {
            let value = arguments.get(name).or_else(|| values.get(name));
            *part = value.map_or(Rewritten::Whole, whole);
        }
    }
}

fn whole(value: &Value) -> Rewritten {
    match value {
        Value::Array(items) => Rewritten::Items((0..items.len()).collect()),
        _ => Rewritten::Whole,
    }
}

/// Arguments and values with the contents in the place of the references.
#[derive(Clone, PartialEq)]
pub(crate) struct Resolved {
    pub(crate) arguments: JsonMap,
    pub(crate) values: JsonMap,
    /// The labels of all contents.
    pub(crate) labels: Vec<Label>,
    pub(crate) rewritten: RewrittenArguments,
}

impl Resolved {
    /// The arguments as they are, for a tool that wants the ids.
    pub(crate) fn unchanged(arguments: &JsonMap, values: &JsonMap) -> Self {
        Self {
            arguments: arguments.clone(),
            values: values.clone(),
            labels: Vec::new(),
            rewritten: RewrittenArguments::default(),
        }
    }

    /// # Errors
    ///
    /// The references are a circle, there are too many, or the state of the session cannot be read.
    pub(crate) fn of(store: &VariableStore, arguments: &JsonMap, values: &JsonMap) -> Result<Self> {
        let mut search = Search {
            store,
            labels: Vec::new(),
            open: Vec::new(),
            has_found: false,
        };
        let mut rewritten = BTreeMap::new();
        let arguments = search.map(arguments, |name, part| {
            rewritten.insert(name.to_owned(), part);
        })?;
        let values = search.map(values, |name, part| {
            // The tool looks at its arguments first.
            if !arguments.contains_key(name) {
                rewritten.insert(name.to_owned(), part);
            }
        })?;
        Ok(Self {
            arguments,
            values,
            labels: search.labels,
            rewritten: RewrittenArguments(rewritten),
        })
    }
}

struct Search<'a> {
    store: &'a VariableStore,
    labels: Vec<Label>,
    /// The contents that are open now, to find a circle.
    open: Vec<String>,
    has_found: bool,
}

impl Search<'_> {
    /// Resolves each value on the first level and tells which ones came from references.
    fn map(&mut self, map: &JsonMap, mut tell: impl FnMut(&str, Rewritten)) -> Result<JsonMap> {
        let mut resolved = JsonMap::new();
        for (name, value) in map {
            self.has_found = false;
            let new = if let Value::Array(items) = value {
                let mut places = BTreeSet::new();
                let mut new = Vec::with_capacity(items.len());
                for (place, item) in items.iter().enumerate() {
                    self.has_found = false;
                    new.push(self.value(item)?);
                    if self.has_found {
                        places.insert(place);
                    }
                }
                if !places.is_empty() {
                    tell(name, Rewritten::Items(places));
                }
                Value::Array(new)
            } else {
                let new = self.value(value)?;
                if self.has_found {
                    // One reference can stand for a whole list.
                    tell(
                        name,
                        if value.is_string() {
                            whole(&new)
                        } else {
                            Rewritten::Whole
                        },
                    );
                }
                new
            };
            resolved.insert(name.clone(), new);
        }
        Ok(resolved)
    }

    fn value(&mut self, value: &Value) -> Result<Value> {
        Ok(match value {
            Value::String(text) => self.text(text)?,
            Value::Array(items) => {
                let items = items.iter().map(|item| self.value(item));
                Value::Array(items.collect::<Result<_>>()?)
            }
            Value::Object(map) => {
                let entries = map.iter();
                let entries = entries.map(|(key, item)| Ok((key.clone(), self.value(item)?)));
                Value::Object(entries.collect::<Result<_>>()?)
            }
            other => other.clone(),
        })
    }

    /// A text that is only a reference becomes the content with its type. Else the content becomes a part of the text.
    fn text(&mut self, text: &str) -> Result<Value> {
        let mut parts = String::new();
        let mut end = 0;
        for found in find(text) {
            let Some(content) = self.look_up(found.id)? else {
                continue;
            };
            self.has_found = true;
            if found.is_bare {
                tracing::warn!(
                    "Resolved a reference without brackets in the argument of a tool. A model must write [var_<id>]."
                );
            }
            let before = text.get(end..found.start).unwrap_or_default();
            let after = text.get(found.end..).unwrap_or_default();
            if end == 0 && before.trim().is_empty() && after.trim().is_empty() {
                return Ok(content);
            }
            parts.push_str(before);
            match content {
                Value::String(content) => parts.push_str(&content),
                other => parts.push_str(&other.to_string()),
            }
            end = found.end;
        }
        parts.push_str(text.get(end..).unwrap_or_default());
        Ok(Value::String(parts))
    }

    /// The content behind an id. An unknown id stays a text: the model can also write about such an id.
    fn look_up(&mut self, id: &str) -> Result<Option<Value>> {
        if self.open.iter().any(|open| open == id) {
            return Err(refused(
                "The references to hidden contents are a circle (cycle).",
            ));
        }
        if self.open.len() >= MAX_DEPTH {
            return Err(refused(
                "The references to hidden contents are over the depth limit.",
            ));
        }
        let Some(variable) = self.store.get(id)? else {
            return Ok(None);
        };
        if self.labels.len() >= MAX_COUNT {
            return Err(refused(
                "The references to hidden contents are over the count limit.",
            ));
        }
        self.labels.push(variable.label);
        let mut content = variable.content;
        if self.store.origin(id)?.as_deref() == Some(QUARANTINE) {
            content = answer_of(content);
        }
        self.open.push(id.to_owned());
        let content = self.value(&content);
        self.open.pop();
        content.map(Some)
    }
}

/// The text of the answer of the isolated model call.
fn answer_of(content: Value) -> Value {
    let parsed = match &content {
        Value::String(text) => serde_json::from_str(text).ok(),
        _ => Some(content.clone()),
    };
    let answer = parsed.and_then(|parsed: Value| parsed.get("response").cloned());
    answer.unwrap_or(content)
}

fn refused(text: &str) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}

/// A reference in a text.
struct Found<'a> {
    id: &'a str,
    start: usize,
    end: usize,
    is_bare: bool,
}

/// Finds `[var_<hex>]`, and `var_<hex>` as a word with enough digits. It reads the text one time.
fn find(text: &str) -> impl Iterator<Item = Found<'_>> {
    let mut free = 0;
    text.match_indices("var_")
        .filter_map(move |(start, prefix)| {
            if start < free {
                return None;
            }
            let digits = text.get(start + prefix.len()..)?;
            let is_digit = |letter: char| letter.is_ascii_hexdigit();
            let digits = digits.len() - digits.trim_start_matches(is_digit).len();
            let end = start + prefix.len() + digits;
            let (before, id, after) = (text.get(..start)?, text.get(start..end)?, text.get(end..)?);
            let (open, close) = (before.trim_end(), after.trim_start());
            let found = if digits > 0 && open.ends_with('[') && close.starts_with(']') {
                Found {
                    id,
                    start: open.len() - 1,
                    end: text.len() - close.len() + 1,
                    is_bare: false,
                }
            } else {
                let is_word = |letter: Option<char>| {
                    letter.is_some_and(|letter| letter.is_alphanumeric() || letter == '_')
                };
                let is_inside =
                    is_word(before.chars().next_back()) || is_word(after.chars().next());
                if digits < MIN_BARE_DIGITS || is_inside {
                    return None;
                }
                Found {
                    id,
                    start,
                    end,
                    is_bare: true,
                }
            };
            free = found.end;
            Some(found)
        })
}
