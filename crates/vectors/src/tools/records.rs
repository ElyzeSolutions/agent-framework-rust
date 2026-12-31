//! What the tools for records by key have in common.

use agent_framework_core::{ArgumentError, Tool, ToolError};
use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use serde_json::{Value, json};

use super::wrong_argument;
use crate::collection::{Collection, List, Record};
use crate::filter::{Filter, check};
use crate::key::Key;

/// The settings that each of these tools has.
#[derive(Clone)]
pub(super) struct Settings {
    pub(super) name: String,
    pub(super) description: String,
    pub(super) needs_approval: bool,
    pub(super) filter: Option<Filter>,
    pub(super) max_items: usize,
}

impl Settings {
    pub(super) fn new(name: &str, description: &str, needs_approval: bool) -> Self {
        Self {
            name: name.to_owned(),
            description: description.to_owned(),
            needs_approval,
            filter: None,
            max_items: 100,
        }
    }

    pub(super) fn check<T: Record>(&self, collection: &Collection<T>) -> Result<()> {
        if self.max_items == 0 {
            return Err(Error::new(
                ErrorKind::InvalidValue,
                "max_items must be greater than zero.",
            ));
        }
        let definition = Some(&**collection.definition());
        let filter = self.filter.as_ref();
        filter.map_or(Ok(()), |filter| check(filter, definition, false))
    }

    /// The schema of a tool with one list.
    pub(super) fn schema(&self, list: &str, item: &Value) -> Value {
        json!({
            "type": "object",
            "properties": {
                list: {"type": "array", "items": item, "minItems": 1, "maxItems": self.max_items},
            },
            "required": [list],
            "additionalProperties": false,
        })
    }

    pub(super) fn finish(&self, tool: Tool) -> Tool {
        tool.change(|spec| spec.needs_approval = self.needs_approval)
    }

    /// Takes the list out of the arguments. A model can ignore the limit of the schema.
    pub(super) fn take_list(
        &self,
        arguments: &mut JsonMap,
        name: &str,
    ) -> Result<Vec<Value>, ToolError> {
        let wrong =
            |rule: String, detail: String| Err(ArgumentError::new(name, rule, detail).into());
        let Some(Value::Array(items)) = arguments.remove(name) else {
            return wrong(
                "must be a list".to_owned(),
                format!("{name} must be a sequence."),
            );
        };
        let most = self.max_items;
        if items.is_empty() {
            return wrong(
                "must not be empty".to_owned(),
                format!("{name} must not be empty."),
            );
        }
        if items.len() > most {
            return wrong(
                format!("cannot have more than {most} items"),
                format!("{name} cannot contain more than {most} items."),
            );
        }
        Ok(items)
    }

    pub(super) fn take_keys<T: Record>(
        &self,
        arguments: &mut JsonMap,
        collection: &Collection<T>,
    ) -> Result<Vec<Key>, ToolError> {
        let ty = collection.definition().key_type();
        let keys = self.take_list(arguments, "keys")?;
        keys.iter()
            .map(|key| {
                let key = Key::from_json(key, ty);
                key.map_err(|error| wrong_argument("keys", "has a key of a wrong form", &error))
            })
            .collect()
    }

    /// The records with these keys that are inside of the filter: `None` when the tool has no filter.
    pub(super) fn list_of(&self, keys: &[Key], key_field: &str) -> Option<List> {
        let filter = Filter::all([
            self.filter.clone()?,
            Filter::is_in(key_field, keys.iter().collect::<crate::FilterValue>()),
        ]);
        Some(List::new().filter(filter).top(keys.len()))
    }
}

/// A filter that needs both.
pub(super) fn join(scope: Option<&Filter>, own: Option<Filter>) -> Option<Filter> {
    match (scope.cloned(), own) {
        (Some(scope), Some(own)) => Some(Filter::all([scope, own])),
        (scope, own) => scope.or(own),
    }
}

/// The setters that each of these tools has.
macro_rules! common_setters {
    () => {
        /// Sets the name that the model sees.
        pub fn name(mut self, name: impl Into<String>) -> Self {
            self.settings.name = name.into();
            self
        }

        /// Sets what the model reads about the tool.
        pub fn description(mut self, text: impl Into<String>) -> Self {
            self.settings.description = text.into();
            self
        }

        /// Sets if a person must say yes before each call.
        pub fn needs_approval(mut self, needs_approval: bool) -> Self {
            self.settings.needs_approval = needs_approval;
            self
        }

        /// Adds a filter to the one of the tool: a record must fit both.
        pub(crate) fn within(mut self, scope: Option<&Filter>) -> Self {
            self.settings.filter = join(scope, self.settings.filter);
            self
        }

        /// Sets the most items of one call. Without it: 100.
        pub fn max_items(mut self, count: usize) -> Self {
            self.settings.max_items = count;
            self
        }
    };
}
pub(super) use common_setters;
