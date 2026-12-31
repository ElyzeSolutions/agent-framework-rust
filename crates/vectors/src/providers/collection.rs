//! The tools for a collection, for an agent.

use std::collections::HashSet;

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::{BoxFuture, ContextProvider, Tool, Turn};
use agent_framework_types::{Error, ErrorKind, Result};

use crate::collection::{Collection, Record};
use crate::filter::Filter;
use crate::tools::{DeleteTool, GetTool, SearchTool, UpsertTool};

/// Gives an agent the tools for a collection of the program, with instructions for them.
///
/// The program makes the collection and owns its records. For the messages of the agent itself there is
/// [`VectorHistory`](super::VectorHistory).
///
/// ```
/// use agent_framework_vectors::providers::CollectionProvider;
/// use agent_framework_vectors::{Collection, Filter};
///
/// # fn run(notes: &Collection<serde_json::Map<String, serde_json::Value>>) -> agent_framework_types::Result<()> {
/// let scope = Filter::eq("tenant", "acme");
/// let provider = CollectionProvider::builder(notes, scope)
///     .without_delete()
///     .search(|tool| tool.top(10))
///     .build()?;
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct CollectionProvider {
    id: String,
    tools: Vec<Tool>,
    instructions: Vec<String>,
}

impl CollectionProvider {
    /// All four tools. A person must say yes before `upsert` and `delete`.
    ///
    /// Each tool sees only the records inside of the scope; see [`tools`](crate::tools) for what this protects. `None` says that there is
    /// no scope.
    pub fn builder<T: Record>(
        collection: &Collection<T>,
        scope: impl Into<Option<Filter>>,
    ) -> CollectionProviderBuilder<T> {
        CollectionProviderBuilder {
            id: "vector_collection".to_owned(),
            scope: scope.into(),
            upsert: Some(UpsertTool::new(collection)),
            get: Some(GetTool::new(collection)),
            delete: Some(DeleteTool::new(collection)),
            search: Some(SearchTool::new(collection.clone())),
            more_tools: Vec::new(),
            instructions: None,
        }
    }

    /// The tools, in the order in which the model gets them.
    #[must_use]
    pub fn tools(&self) -> &[Tool] {
        &self.tools
    }

    /// The instructions.
    #[must_use]
    pub fn instructions(&self) -> &[String] {
        &self.instructions
    }
}

impl ContextProvider for CollectionProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        mark_feature_used(features::VECTOR_COLLECTION_CONTEXT_PROVIDER);
        Box::pin(async move {
            for text in &self.instructions {
                turn.add_instructions(text.as_str());
            }
            for tool in &self.tools {
                turn.add_tool(tool.clone());
            }
            Ok(())
        })
    }
}

/// The settings of a [`CollectionProvider`].
#[must_use]
pub struct CollectionProviderBuilder<T> {
    id: String,
    scope: Option<Filter>,
    upsert: Option<UpsertTool<T>>,
    get: Option<GetTool<T>>,
    delete: Option<DeleteTool<T>>,
    search: Option<SearchTool<T>>,
    more_tools: Vec<Tool>,
    instructions: Option<Vec<String>>,
}

impl<T: Record> CollectionProviderBuilder<T> {
    /// Sets the id of the provider.
    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.id = id.into();
        self
    }

    /// Changes the tool `upsert`. The scope stays, whatever filter the tool gets here.
    pub fn upsert(mut self, change: impl FnOnce(UpsertTool<T>) -> UpsertTool<T>) -> Self {
        self.upsert = self.upsert.map(change);
        self
    }

    /// Changes the tool `get`. The scope stays, whatever filter the tool gets here.
    pub fn get(mut self, change: impl FnOnce(GetTool<T>) -> GetTool<T>) -> Self {
        self.get = self.get.map(change);
        self
    }

    /// Changes the tool `delete`. The scope stays, whatever filter the tool gets here.
    pub fn delete(mut self, change: impl FnOnce(DeleteTool<T>) -> DeleteTool<T>) -> Self {
        self.delete = self.delete.map(change);
        self
    }

    /// Changes the tool `search`. The scope stays, whatever filter the tool gets here.
    pub fn search(mut self, change: impl FnOnce(SearchTool<T>) -> SearchTool<T>) -> Self {
        self.search = self.search.map(change);
        self
    }

    /// Leaves out the tool `upsert`.
    pub fn without_upsert(mut self) -> Self {
        self.upsert = None;
        self
    }

    /// Leaves out the tool `get`.
    pub fn without_get(mut self) -> Self {
        self.get = None;
        self
    }

    /// Leaves out the tool `delete`.
    pub fn without_delete(mut self) -> Self {
        self.delete = None;
        self
    }

    /// Leaves out the tool `search`.
    pub fn without_search(mut self) -> Self {
        self.search = None;
        self
    }

    /// Sets the most items of one call for `upsert`, `get` and `delete`.
    pub fn max_items(self, count: usize) -> Self {
        self.upsert(|tool| tool.max_items(count))
            .get(|tool| tool.max_items(count))
            .delete(|tool| tool.max_items(count))
    }

    /// Sets for all four tools if a person must say yes before each call.
    pub fn needs_approval(self, needs_approval: bool) -> Self {
        self.upsert(|tool| tool.needs_approval(needs_approval))
            .get(|tool| tool.needs_approval(needs_approval))
            .delete(|tool| tool.needs_approval(needs_approval))
            .search(|tool| tool.needs_approval(needs_approval))
    }

    /// Adds a tool of the program, for example a second search. It has only its own filter and **not** the scope.
    pub fn tool(mut self, tool: Tool) -> Self {
        self.more_tools.push(tool);
        self
    }

    /// Sets the instructions. An empty list gives none.
    pub fn instructions<S: Into<String>>(mut self, texts: impl IntoIterator<Item = S>) -> Self {
        self.instructions = Some(texts.into_iter().map(Into::into).collect());
        self
    }

    /// Makes the provider.
    ///
    /// # Errors
    ///
    /// A tool has a wrong setting, or two tools have the same name.
    pub fn build(self) -> Result<CollectionProvider> {
        let scope = self.scope.as_ref();
        let upsert = self
            .upsert
            .map(|tool| tool.within(scope).build())
            .transpose()?;
        let get = self
            .get
            .map(|tool| tool.within(scope).build())
            .transpose()?;
        let delete = self
            .delete
            .map(|tool| tool.within(scope).build())
            .transpose()?;
        let search = self
            .search
            .map(|tool| tool.within(scope).build())
            .transpose()?;
        let instructions = self.instructions.unwrap_or_else(|| {
            instructions(
                [&upsert, &get, &delete, &search].map(|tool| tool.as_ref().map(Tool::name)),
            )
        });
        let tools = [upsert, get, delete, search]
            .into_iter()
            .flatten()
            .chain(self.more_tools);
        let tools: Vec<_> = tools
            .map(|tool| tool.with_property("context_source", self.id.as_str()))
            .collect();
        let names: HashSet<_> = tools.iter().map(Tool::name).collect();
        if names.len() != tools.len() {
            return Err(Error::new(
                ErrorKind::InvalidValue,
                "Vector collection tool names must be unique.",
            ));
        }
        Ok(CollectionProvider {
            id: self.id,
            tools,
            instructions,
        })
    }
}

fn instructions([upsert, get, delete, search]: [Option<&str>; 4]) -> Vec<String> {
    let mut texts = vec![
        "Use the available vector collection tools as the source of truth for stored records."
            .to_owned(),
    ];
    if let (Some(get), Some(search)) = (get, search) {
        texts.push(format!(
            "Use {get} when record keys are known; use {search} to find records by similarity."
        ));
    }
    if let Some(upsert) = upsert {
        texts.push(format!(
            "Use {upsert} to create or update collection records."
        ));
    }
    if let Some(delete) = delete {
        texts.push(format!(
            "Use {delete} only when collection records should be removed."
        ));
    }
    texts
}
