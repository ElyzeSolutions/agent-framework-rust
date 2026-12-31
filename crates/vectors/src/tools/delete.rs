//! Deletes records by key.

use agent_framework_core::{IntoToolOutput, Json, Tool, ToolContext, ToolError};
use agent_framework_types::{Content, JsonMap, Result};
use serde_json::{Value, json};

use super::records::{Settings, common_setters, join};
use crate::collection::{Collection, Record};
use crate::filter::Filter;
use crate::key::Key;

/// A tool that deletes records by key. A person must say yes first.
///
/// The answer is `{"processed_keys": […]}`.
#[must_use]
pub struct DeleteTool<T> {
    collection: Collection<T>,
    settings: Settings,
}

impl<T> Clone for DeleteTool<T> {
    fn clone(&self) -> Self {
        Self {
            collection: self.collection.clone(),
            settings: self.settings.clone(),
        }
    }
}

impl<T: Record> DeleteTool<T> {
    /// A tool with the name `delete`.
    pub fn new(collection: &Collection<T>) -> Self {
        let description = "Delete vector collection records by their keys.";
        Self {
            collection: collection.clone(),
            settings: Settings::new("delete", description, true),
        }
    }

    common_setters!();

    /// Sets which records the tool can delete. The tool reads the records first and deletes only the keys that it finds.
    ///
    /// These are two steps: a record that changes between them is deleted by its key.
    pub fn filter(mut self, filter: impl Into<Option<Filter>>) -> Self {
        self.settings.filter = filter.into();
        self
    }

    /// Makes the tool. A mistake in the settings is an error here.
    ///
    /// # Errors
    ///
    /// A wrong filter, or a key type without a JSON schema.
    pub fn build(self) -> Result<Tool> {
        self.settings.check(&self.collection)?;
        let key = Key::json_schema(self.collection.definition().key_type())?;
        let schema = self.settings.schema("keys", &key);
        let settings = self.settings.clone();
        let (name, description) = (settings.name.clone(), settings.description.clone());
        let tool = Tool::with_schema(
            name,
            description,
            schema,
            move |arguments: JsonMap, _: ToolContext| {
                let tool = self.clone();
                async move { tool.run(arguments).await }
            },
        );
        Ok(settings.finish(tool))
    }

    async fn run(&self, mut arguments: JsonMap) -> Result<Vec<Content>, ToolError> {
        let collection = &self.collection;
        let definition = collection.definition();
        let mut keys = self.settings.take_keys(&mut arguments, collection)?;
        if let Some(list) = self.settings.list_of(&keys, definition.key().name()) {
            let records = collection.list_stored(list).await?;
            let found = records.iter().map(|record| record.key(definition));
            keys = found.filter_map(Result::transpose).collect::<Result<_>>()?;
        }
        let answer: Vec<Value> = keys.iter().map(Key::to_json).collect();
        collection.delete(keys).await?;
        Json(json!({"processed_keys": answer})).into_tool_output()
    }
}
