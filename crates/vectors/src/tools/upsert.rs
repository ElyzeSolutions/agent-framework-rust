//! Writes records.

use std::collections::BTreeSet;

use agent_framework_core::{ArgumentError, IntoToolOutput, Json, Tool, ToolContext, ToolError};
use agent_framework_types::{Content, Error, ErrorKind, JsonMap, Result};
use serde_json::{Value, json};

use super::records::{Settings, common_setters, join};
use super::wrong_argument;
use crate::collection::{Collection, Record, UpsertOptions};
use crate::filter::{Condition, Filter, to_condition};
use crate::key::Key;

/// A tool that writes records. A person must say yes first.
///
/// The answer is `{"keys": […]}`. A record with a known key is replaced as a whole.
#[must_use]
pub struct UpsertTool<T> {
    collection: Collection<T>,
    settings: Settings,
    options: UpsertOptions,
    optional: BTreeSet<String>,
}

/// The tool without the settings that only the builder needs.
struct Body<T> {
    collection: Collection<T>,
    settings: Settings,
    options: UpsertOptions,
    scope: Option<Condition>,
}

impl<T: Record> UpsertTool<T> {
    /// A tool with the name `upsert`.
    pub fn new(collection: &Collection<T>) -> Self {
        let description = "Upsert records into the vector collection.";
        Self {
            collection: collection.clone(),
            settings: Settings::new("upsert", description, true),
            options: UpsertOptions::default(),
            optional: BTreeSet::new(),
        }
    }

    common_setters!();

    /// Sets a filter that each new record must fit. The check is in this program, before any vector is made.
    ///
    /// It sees the new record and not the one that it replaces. So it keeps groups apart only when the key itself belongs to a group,
    /// for example when it starts with the name of the group.
    pub fn filter(mut self, filter: impl Into<Option<Filter>>) -> Self {
        self.settings.filter = filter.into();
        self
    }

    /// Sets which vectors the framework makes, and the options for it.
    pub fn options(mut self, options: UpsertOptions) -> Self {
        self.options = options;
        self
    }

    /// The model can leave out these fields. The record type needs a default for them (`#[serde(default)]`).
    ///
    /// A key that the store can make is always such a field: its type is an `Option`.
    pub fn optional<S: Into<String>>(mut self, fields: impl IntoIterator<Item = S>) -> Self {
        self.optional.extend(fields.into_iter().map(Into::into));
        self
    }

    /// Makes the tool. A mistake in the settings is an error here.
    ///
    /// # Errors
    ///
    /// A wrong filter, an unknown optional field, or a key type without a JSON schema.
    pub fn build(self) -> Result<Tool> {
        let definition = self.collection.definition();
        self.settings.check(&self.collection)?;
        let filter = self.settings.filter.as_ref();
        let scope = filter
            .map(|filter| to_condition(filter, definition))
            .transpose()?;
        if let Some(scope) = &scope {
            scope.check_local("The filter of an upsert tool")?;
        }
        let schema = self.settings.schema("records", &self.record_schema()?);
        let settings = self.settings.clone();
        let (name, description) = (settings.name.clone(), settings.description.clone());
        let body = std::sync::Arc::new(Body {
            collection: self.collection,
            settings: self.settings,
            options: self.options,
            scope,
        });
        let tool = Tool::with_schema(
            name,
            description,
            schema,
            move |arguments: JsonMap, _: ToolContext| {
                let body = std::sync::Arc::clone(&body);
                async move { body.run(arguments).await }
            },
        );
        Ok(settings.finish(tool))
    }

    fn record_schema(&self) -> Result<Value> {
        let definition = self.collection.definition();
        let unknown = self.optional.iter().find(|name| {
            let mut fields = definition.fields().iter();
            !fields.any(|field| field.name() == name.as_str())
        });
        if let Some(name) = unknown {
            return Err(Error::new(
                ErrorKind::InvalidValue,
                format!("Optional field '{name}' is not part of the vector store definition."),
            ));
        }
        let mut properties = JsonMap::new();
        let mut required = Vec::new();
        for field in definition.fields() {
            let schema = match field.ty() {
                _ if field.is_key() => self.collection.raw().key_json_schema()?,
                Some(ty) => ty.json_schema(),
                None => json!({"anyOf": [
                    {"type": "array", "items": {"type": "number"}},
                    {"type": "string"},
                    {"type": "null"},
                ]}),
            };
            properties.insert(field.name().to_owned(), schema);
            if !field.is_auto_generated() && !self.optional.contains(field.name()) {
                required.push(field.name());
            }
        }
        Ok(json!({
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false,
        }))
    }
}

impl<T: Record> Body<T> {
    async fn run(&self, mut arguments: JsonMap) -> Result<Vec<Content>, ToolError> {
        let records = self.settings.take_list(&mut arguments, "records")?;
        let records = records.into_iter().map(|record| self.read(record));
        let records: Vec<T> = records.collect::<Result<_, _>>()?;
        self.check_scope(&records)?;
        let keys = self.collection.upsert_with(&records, &self.options).await?;
        let keys: Vec<_> = keys.iter().map(Key::to_json).collect();
        Json(json!({"keys": keys})).into_tool_output()
    }

    fn read(&self, record: Value) -> Result<T, ToolError> {
        let wrong =
            |error: &Error| wrong_argument("records", "has a record of a wrong form", error);
        let definition = self.collection.definition();
        let Value::Object(mut record) = record else {
            let error = Error::new(ErrorKind::InvalidType, "Each record must be a mapping.");
            return Err(wrong(&error));
        };
        // A name that the schema does not have would get lost without a word.
        let is_known = |name: &&String| {
            definition
                .fields()
                .iter()
                .any(|field| field.name() == *name)
        };
        if let Some(name) = record.keys().find(|name| !is_known(name)) {
            let text = format!("Record field '{name}' is not part of the vector store definition.");
            return Err(wrong(&Error::new(ErrorKind::InvalidValue, text)));
        }
        if let Some(key) = record
            .get_mut(definition.key().name())
            .filter(|key| !key.is_null())
        {
            let read = Key::from_json(key, definition.key_type()).map_err(|error| wrong(&error))?;
            *key = read.to_json();
        }
        serde_json::from_value(Value::Object(record)).map_err(|error| wrong(&error.into()))
    }

    fn check_scope(&self, records: &[T]) -> Result<(), ToolError> {
        let Some(scope) = &self.scope else {
            return Ok(());
        };
        let mut outside = Vec::new();
        for (index, record) in records.iter().enumerate() {
            if !scope.matches(&self.collection.values_of(record)?)? {
                outside.push(index.to_string());
            }
        }
        if outside.is_empty() {
            return Ok(());
        }
        let detail = format!(
            "records at indexes {} do not satisfy the configured scope filter.",
            outside.join(", ")
        );
        Err(ArgumentError::new(
            "records",
            "has records outside of the allowed scope",
            detail,
        )
        .into())
    }
}
