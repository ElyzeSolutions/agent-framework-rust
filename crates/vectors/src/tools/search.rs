//! Finds records near a question.

use std::marker::PhantomData;
use std::sync::Arc;

use agent_framework_core::{ArgumentError, IntoToolOutput, Json, Tool, ToolContext, ToolError};
use agent_framework_types::{Content, Error, ErrorKind, JsonMap, Result};
use futures_util::StreamExt;
use serde::Serialize;
use serde_json::{Value, json};

use super::records::join;
use super::{Mapper, PageValue, mapper};
use crate::collection::{Search, VectorSearch};
use crate::embedding::EmbeddingOptions;
use crate::filter::{Filter, Param, check, resolve};
use crate::store::{SearchMode, SearchResult};

/// A tool that finds records near a question of the model.
///
/// The model gives `query`, and the [parameters](Param) of the filter, of `top` and of `skip`. The answer has one content for each result:
/// `{"record": …, "score": …}`, or what a [mapper](Self::map) makes of it.
#[must_use]
pub struct SearchTool<T> {
    name: String,
    description: String,
    needs_approval: bool,
    body: Body<T>,
}

struct Body<T> {
    search: Arc<dyn VectorSearch<T>>,
    mode: SearchMode,
    vector_field: Option<String>,
    top: PageValue,
    skip: PageValue,
    filter: Option<Filter>,
    embedding: Option<EmbeddingOptions>,
    mapper: Mapper<SearchResult<T>>,
    params: Vec<Param>,
    record: PhantomData<fn() -> T>,
}

impl<T: Serialize + Send + 'static> SearchTool<T> {
    /// A tool with the name `search` that gives at most five results.
    pub fn new(search: impl VectorSearch<T> + 'static) -> Self {
        let description =
            "Perform a vector search for data in a vector store using the provided query.";
        Self {
            name: "search".to_owned(),
            description: description.to_owned(),
            needs_approval: false,
            body: Body {
                search: Arc::new(search),
                mode: SearchMode::Vector,
                vector_field: None,
                top: PageValue::Fixed(5),
                skip: PageValue::Fixed(0),
                filter: None,
                embedding: None,
                mapper: mapper(Json),
                params: Vec::new(),
                record: PhantomData,
            },
        }
    }

    /// Sets the name that the model sees.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    /// Sets what the model reads about the tool.
    pub fn description(mut self, text: impl Into<String>) -> Self {
        self.description = text.into();
        self
    }

    /// Sets if a person must say yes before each call.
    pub fn needs_approval(mut self, needs_approval: bool) -> Self {
        self.needs_approval = needs_approval;
        self
    }

    /// Sets the kind of search.
    pub fn mode(mut self, mode: SearchMode) -> Self {
        self.body.mode = mode;
        self
    }

    /// Sets the vector field. Without it the search uses the first one.
    pub fn vector_field(mut self, name: impl Into<String>) -> Self {
        self.body.vector_field = Some(name.into());
        self
    }

    /// Sets the most results.
    pub fn top(mut self, top: impl Into<PageValue>) -> Self {
        self.body.top = top.into();
        self
    }

    /// Sets how many results to leave out at the start.
    pub fn skip(mut self, skip: impl Into<PageValue>) -> Self {
        self.body.skip = skip.into();
        self
    }

    /// Sets which records the tool can see. A [`Param`] in it is a value that the model gives.
    pub fn filter(mut self, filter: impl Into<Option<Filter>>) -> Self {
        self.body.filter = filter.into();
        self
    }

    /// Adds a filter to the one of the tool: a record must fit both.
    pub(crate) fn within(mut self, scope: Option<&Filter>) -> Self {
        self.body.filter = join(scope, self.body.filter);
        self
    }

    /// Sets the options for the embedding client.
    pub fn embedding(mut self, options: impl Into<Option<EmbeddingOptions>>) -> Self {
        self.body.embedding = options.into();
        self
    }

    /// Sets what the model gets for each result: a text or contents.
    pub fn map<O: IntoToolOutput>(
        mut self,
        map: impl Fn(SearchResult<T>) -> O + Send + Sync + 'static,
    ) -> Self {
        self.body.mapper = mapper(map);
        self
    }

    /// Makes the tool. A mistake in the settings is an error here.
    ///
    /// # Errors
    ///
    /// A wrong filter or a wrong parameter.
    pub fn build(self) -> Result<Tool> {
        let mut body = self.body;
        if let Some(filter) = &body.filter {
            check(filter, body.search.definition(), true)?;
        }
        body.params = body.find_params()?;
        body.top.check("top", 1)?;
        body.skip.check("skip", 0)?;
        let schema = body.schema()?;
        let body = Arc::new(body);
        let run = move |arguments: JsonMap, _: ToolContext| {
            let body = Arc::clone(&body);
            async move { body.run(arguments).await }
        };
        let tool = Tool::with_schema(self.name, self.description, schema, run);
        Ok(tool.change(|spec| spec.needs_approval = self.needs_approval))
    }
}

impl<T: Send + 'static> Body<T> {
    /// Each parameter once. The same name can stand in several places when it means the same.
    fn find_params(&self) -> Result<Vec<Param>> {
        let mut params: Vec<Param> = Vec::new();
        let in_filter = self.filter.as_ref().map_or_else(Vec::new, Filter::params);
        let in_page = [&self.top, &self.skip]
            .into_iter()
            .filter_map(PageValue::param);
        for param in in_filter.into_iter().chain(in_page) {
            match params.iter().find(|known| known.name() == param.name()) {
                Some(known) if known == param => {}
                Some(_) => {
                    return Err(Error::new(
                        ErrorKind::InvalidValue,
                        format!(
                            "Search parameter '{}' has conflicting declarations.",
                            param.name()
                        ),
                    ));
                }
                None => {
                    param.check()?;
                    param.check_default()?;
                    params.push(param.clone());
                }
            }
        }
        Ok(params)
    }

    fn schema(&self) -> Result<Value> {
        let mut properties = JsonMap::new();
        let query = json!({"type": "string", "description": "The query to search for."});
        properties.insert("query".to_owned(), query);
        let mut required = vec!["query"];
        for param in &self.params {
            properties.insert(param.name().to_owned(), param.schema()?);
            if param.is_required() {
                required.push(param.name());
            }
        }
        Ok(json!({
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false,
        }))
    }

    async fn run(&self, arguments: JsonMap) -> Result<Vec<Content>, ToolError> {
        let Some(Value::String(query)) = arguments.get("query") else {
            let detail = "The search tool 'query' argument must be a string.";
            return Err(ArgumentError::new("query", "must be a text", detail).into());
        };
        for param in &self.params {
            if let Some(value) = arguments.get(param.name()) {
                param
                    .check_value(value)
                    .map_err(|error| wrong_param(param, &error))?;
            }
        }
        let top = self.top.resolve("top", &arguments)?;
        let mut search = Search::text(query)
            .mode(self.mode)
            .top(top)
            .skip(self.skip.resolve("skip", &arguments)?)
            .embedding(self.embedding.clone());
        if let Some(name) = &self.vector_field {
            search = search.vector_field(name);
        }
        if let Some(filter) = &self.filter {
            let filter = resolve(filter, &arguments)?;
            if let Some(filter) = &filter {
                check(filter, self.search.definition(), false)?;
            }
            search = search.filter(filter);
        }
        // The model never gets more than `top`, also when the store gives more.
        let mut results = self.search.search(search).await?.take(top);
        let mut contents = Vec::new();
        while let Some(result) = results.next().await {
            contents.extend((self.mapper)(result?)?);
        }
        Ok(contents)
    }
}

/// The text of the check starts with the name of the parameter, and an [`ArgumentError`] says the name itself.
fn wrong_param(param: &Param, error: &Error) -> ToolError {
    let start = format!("Search parameter '{}' ", param.name());
    let rule = error
        .message()
        .strip_prefix(&start)
        .unwrap_or("has a wrong value");
    ArgumentError::new(param.name(), rule.trim_end_matches('.'), error.message()).into()
}
