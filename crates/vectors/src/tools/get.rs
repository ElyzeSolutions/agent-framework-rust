//! Reads records by key.

use agent_framework_core::{IntoToolOutput, Json, Tool, ToolContext, ToolError};
use agent_framework_types::{Content, JsonMap, Result};
use serde_json::json;

use super::records::{Settings, common_setters, join};
use super::{Mapper, mapper};
use crate::collection::{Collection, GetOptions, Record};
use crate::filter::Filter;
use crate::key::Key;

/// A tool that reads records by key.
///
/// The answer is `{"records": […]}` with the fields of the definition, or the contents of a [mapper](Self::map).
#[must_use]
pub struct GetTool<T> {
    collection: Collection<T>,
    settings: Settings,
    include_vectors: bool,
    mapper: Option<Mapper<T>>,
}

impl<T> Clone for GetTool<T> {
    fn clone(&self) -> Self {
        Self {
            collection: self.collection.clone(),
            settings: self.settings.clone(),
            include_vectors: self.include_vectors,
            mapper: self.mapper.clone(),
        }
    }
}

impl<T: Record> GetTool<T> {
    /// A tool with the name `get`.
    pub fn new(collection: &Collection<T>) -> Self {
        let description = "Get vector collection records by their keys.";
        Self {
            collection: collection.clone(),
            settings: Settings::new("get", description, false),
            include_vectors: false,
            mapper: None,
        }
    }

    common_setters!();

    /// Sets which records the tool can see. A key outside of it is as if it did not exist.
    pub fn filter(mut self, filter: impl Into<Option<Filter>>) -> Self {
        self.settings.filter = filter.into();
        self
    }

    /// Gives the vectors to the model too.
    pub fn include_vectors(mut self) -> Self {
        self.include_vectors = true;
        self
    }

    /// Sets what the model gets for each record: a text or contents.
    pub fn map<O: IntoToolOutput>(mut self, map: impl Fn(T) -> O + Send + Sync + 'static) -> Self {
        self.mapper = Some(mapper(map));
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
        let keys = self.settings.take_keys(&mut arguments, collection)?;
        let key_field = collection.definition().key().name();
        let records = match self.settings.list_of(&keys, key_field) {
            Some(list) if self.include_vectors => collection.list(list.include_vectors()).await?,
            Some(list) => collection.list(list).await?,
            None => {
                let mut options = GetOptions::new();
                options.include_vectors = self.include_vectors;
                collection.get_with(keys, &options).await?
            }
        };
        if let Some(map) = &self.mapper {
            let mut contents = Vec::new();
            for record in records {
                contents.extend(map(record)?);
            }
            return Ok(contents);
        }
        let records = records
            .iter()
            .map(|record| collection.to_json(record, self.include_vectors));
        Json(json!({"records": records.collect::<Result<Vec<_>>>()?})).into_tool_output()
    }
}
