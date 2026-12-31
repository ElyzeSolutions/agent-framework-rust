//! Tasks, and the list of them.

use std::collections::BTreeSet;
use std::fmt;

use agent_framework_core::types::{Error, ErrorKind, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::state::type_name;

/// One task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Value")]
#[non_exhaustive]
pub struct TodoItem {
    /// The number of the task. The list never uses a number again.
    pub id: i64,
    /// What to do, in short.
    pub title: String,
    /// What to do, in detail.
    pub description: Option<String>,
    /// The task is done.
    pub is_complete: bool,
}

impl TodoItem {
    /// An open task without a description.
    pub fn new(id: i64, title: impl Into<String>) -> Self {
        Self {
            id,
            title: title.into(),
            description: None,
            is_complete: false,
        }
    }

    /// Adds a description.
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }
}

impl TryFrom<Value> for TodoItem {
    type Error = Error;

    fn try_from(item: Value) -> Result<Self> {
        let field = |name| item.get(name).unwrap_or(&Value::Null);
        let invalid = |text| Err(Error::new(ErrorKind::InvalidValue, text));
        let Some(id) = field("id").as_i64() else {
            return invalid("Todo item id must be an integer.");
        };
        let title = field("title").as_str().unwrap_or_default();
        if title.trim().is_empty() {
            return invalid("Todo item title must be a non-empty string.");
        }
        let description = match field("description") {
            Value::Null => None,
            Value::String(text) => Some(text.clone()),
            _ => return invalid("Todo item description must be a string or null."),
        };
        let is_complete = match item.get("is_complete") {
            None => false,
            Some(Value::Bool(is_complete)) => *is_complete,
            Some(_) => return invalid("Todo item is_complete must be a boolean."),
        };
        Ok(Self {
            id,
            title: title.to_owned(),
            description,
            is_complete,
        })
    }
}

/// The line of the task in the message for the model.
impl fmt::Display for TodoItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = if self.is_complete { "done" } else { "open" };
        write!(f, "- {} [{state}] {}", self.id, self.title)?;
        match self.description.as_deref() {
            None | Some("") => Ok(()),
            Some(description) => write!(f, ": {description}"),
        }
    }
}

/// A task that is not in a list yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Value")]
pub struct TodoInput {
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
}

impl TodoInput {
    /// A task without a description. Spaces around the title go away.
    ///
    /// # Errors
    ///
    /// The title is blank.
    pub fn new(title: impl AsRef<str>) -> Result<Self> {
        let title = title.as_ref().trim();
        if title.is_empty() {
            let text = "Todo input title must be a non-empty string.";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        Ok(Self {
            title: title.to_owned(),
            description: None,
        })
    }

    /// Adds a description.
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// What to do, in short.
    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    /// What to do, in detail.
    #[must_use]
    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }
}

impl TryFrom<Value> for TodoInput {
    type Error = Error;

    fn try_from(input: Value) -> Result<Self> {
        let invalid = |text| Error::new(ErrorKind::InvalidValue, text);
        let title = input.get("title").and_then(Value::as_str);
        let title = title.ok_or_else(|| invalid("Todo input title must be a string."))?;
        let new = Self::new(title)?;
        match input.get("description") {
            None | Some(Value::Null) => Ok(new),
            Some(Value::String(description)) => Ok(new.with_description(description)),
            Some(_) => Err(invalid("Todo input description must be a string or null.")),
        }
    }
}

/// The tasks of a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodoList {
    items: Vec<TodoItem>,
    next_id: i64,
}

impl Default for TodoList {
    fn default() -> Self {
        Self::new(Vec::new(), 1)
    }
}

impl TodoList {
    /// A list, and the number of its next task. A number that a task could have already becomes a higher one.
    #[must_use]
    pub fn new(items: Vec<TodoItem>, next_id: i64) -> Self {
        let highest = items.iter().map(|item| item.id).max().unwrap_or_default();
        let next_id = next_id.max(highest.saturating_add(1));
        Self { items, next_id }
    }

    /// The tasks, in the order in which they came.
    #[must_use]
    pub fn items(&self) -> &[TodoItem] {
        &self.items
    }

    /// The number of the next task.
    #[must_use]
    pub fn next_id(&self) -> i64 {
        self.next_id
    }

    /// Adds a task. Spaces around the description go away.
    pub fn add(&mut self, input: TodoInput) -> &TodoItem {
        let id = self.next_id;
        self.next_id = id.saturating_add(1);
        let description = input.description.map(|text| text.trim().to_owned());
        self.items.push_mut(TodoItem {
            id,
            title: input.title,
            description,
            is_complete: false,
        })
    }

    /// Marks tasks as done. The answer is the number of tasks that were open.
    pub fn complete(&mut self, ids: &BTreeSet<i64>) -> usize {
        let open = |item: &&mut TodoItem| !item.is_complete && ids.contains(&item.id);
        let changed = self.items.iter_mut().filter(open);
        changed.map(|item| item.is_complete = true).count()
    }

    /// Removes tasks. The answer is the number of tasks that were there.
    pub fn remove(&mut self, ids: &BTreeSet<i64>) -> usize {
        let before = self.items.len();
        self.items.retain(|item| !ids.contains(&item.id));
        before - self.items.len()
    }

    /// The two values that a store keeps. A list that nobody could load again is an error, so call it before the old list goes away.
    pub(super) fn to_json(&self) -> Result<(Value, Value)> {
        let is_blank = |item: &TodoItem| item.title.trim().is_empty();
        if let Some(position) = self.items.iter().position(is_blank) {
            let text = format!("Todo item at index {position} must have a non-empty title.");
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        Ok((json!(self.items), json!(self.next_id)))
    }

    /// Reads what a store kept. `place` starts the error about a list with a wrong form, `items_in` names the place in the error about
    /// one task.
    pub(super) fn from_json(
        saved: &serde_json::Map<String, Value>,
        place: &str,
        items_in: &str,
    ) -> Result<Self> {
        let damaged = |text| Error::new(ErrorKind::Storage, text);
        let items: &[Value] = match saved.get("items") {
            None => &[],
            Some(Value::Array(items)) => items,
            Some(other) => {
                let got = type_name(other);
                let text = format!("{place} has a non-list 'items' field; got {got}.");
                return Err(damaged(text));
            }
        };
        let next_id = match saved.get("next_id") {
            None => 1,
            Some(number) => number.as_i64().ok_or_else(|| {
                let got = type_name(number);
                damaged(format!(
                    "{place} has a non-integer 'next_id' field; got {got}."
                ))
            })?,
        };
        let read = |(position, item): (usize, &Value)| {
            if !item.is_object() {
                let got = type_name(item);
                return Err(damaged(format!(
                    "Todo item at index {position} in {items_in} must be a mapping; got {got}."
                )));
            }
            let item = TodoItem::try_from(item.clone());
            item.map_err(|error| {
                damaged(format!(
                    "Todo item at index {position} in {items_in} is damaged: {error}"
                ))
            })
        };
        let items: Result<_> = items.iter().enumerate().map(read).collect();
        Ok(Self::new(items?, next_id))
    }
}
