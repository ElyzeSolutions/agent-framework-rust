//! Makes tools.

use std::sync::Arc;

use agent_framework_types::{Content, JsonMap};
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::{
    ArgumentError, Execution, Inner, IntoToolOutput, Tool, ToolBody, ToolContext, ToolError,
    ToolRunner, ToolSpec, canonical_schema,
};
use crate::BoxFuture;

struct Function<F>(F);

impl<F, B> ToolBody for Function<F>
where
    F: Fn(JsonMap, ToolContext) -> B + Send + Sync,
    B: Future<Output = Result<Vec<Content>, ToolError>> + Send + 'static,
{
    fn call(
        &self,
        arguments: JsonMap,
        context: ToolContext,
    ) -> BoxFuture<'_, Result<Vec<Content>, ToolError>> {
        Box::pin((self.0)(arguments, context))
    }
}

impl Tool {
    /// A tool of an async function with typed arguments. The schema comes from the type.
    ///
    /// ```
    /// # #[cfg(feature = "schema")] {
    /// use agent_framework_core::Tool;
    ///
    /// #[derive(serde::Deserialize, schemars::JsonSchema)]
    /// struct City {
    ///     /// The name of the city.
    ///     name: String,
    /// }
    ///
    /// let weather = Tool::new("weather", "The weather in a city.", async |city: City| {
    ///     format!("Sunny in {}", city.name)
    /// });
    /// assert_eq!(weather.name(), "weather");
    /// # }
    /// ```
    #[cfg(feature = "schema")]
    pub fn new<A, F, B>(name: impl Into<String>, description: impl Into<String>, run: F) -> Self
    where
        A: DeserializeOwned + schemars::JsonSchema + Send + 'static,
        F: Fn(A) -> B + Send + Sync + 'static,
        B: Future<Output: IntoToolOutput> + Send + 'static,
    {
        Self::with_context(name, description, move |arguments: A, _| run(arguments))
    }

    /// The same as [`Tool::new`], and the function also gets the context: the session, values of the program, the live tools.
    #[cfg(feature = "schema")]
    pub fn with_context<A, F, B>(
        name: impl Into<String>,
        description: impl Into<String>,
        run: F,
    ) -> Self
    where
        A: DeserializeOwned + schemars::JsonSchema + Send + 'static,
        F: Fn(A, ToolContext) -> B + Send + Sync + 'static,
        B: Future<Output: IntoToolOutput> + Send + 'static,
    {
        Self::with_schema(name, description, super::schema_of::<A>(), run)
    }

    /// A tool with a JSON schema that the program wrote. Use [`JsonMap`] as the type of the arguments when there is no Rust type.
    pub fn with_schema<A, F, B>(
        name: impl Into<String>,
        description: impl Into<String>,
        schema: Value,
        run: F,
    ) -> Self
    where
        A: DeserializeOwned + Send + 'static,
        F: Fn(A, ToolContext) -> B + Send + Sync + 'static,
        B: Future<Output: IntoToolOutput> + Send + 'static,
    {
        let body = Function(move |arguments: JsonMap, context: ToolContext| {
            let call = serde_json::from_value(Value::Object(arguments))
                .map(|arguments| run(arguments, context));
            async move {
                match call {
                    Ok(call) => call.await.into_tool_output(),
                    Err(error) => Err(ArgumentError::from(&error).into()),
                }
            }
        });
        Self::from_body(name, description, schema, body)
    }

    /// A tool of a function that blocks its thread. It runs on a thread for such work, so it does not stop other runs.
    pub fn blocking<A, F, O>(
        name: impl Into<String>,
        description: impl Into<String>,
        schema: Value,
        run: F,
    ) -> Self
    where
        A: DeserializeOwned + Send + 'static,
        F: Fn(A) -> O + Send + Sync + 'static,
        O: IntoToolOutput + Send + 'static,
    {
        let run = Arc::new(run);
        Self::with_schema(name, description, schema, move |arguments: A, _| {
            let run = Arc::clone(&run);
            async move {
                let work = tokio::task::spawn_blocking(move || run(arguments).into_tool_output());
                work.await.map_err(ToolError::failed)?
            }
        })
    }

    /// A tool of a type that implements [`ToolBody`].
    pub fn from_body(
        name: impl Into<String>,
        description: impl Into<String>,
        schema: Value,
        body: impl ToolBody + 'static,
    ) -> Self {
        let runner = ToolRunner::Local(Arc::new(body));
        Self::from_parts(ToolSpec::new(name, description, schema), runner)
    }

    /// Declares a tool that the host of the program runs. The run pauses when the model calls it.
    pub fn declaration(
        name: impl Into<String>,
        description: impl Into<String>,
        schema: Value,
    ) -> Self {
        Self::from_parts(ToolSpec::new(name, description, schema), ToolRunner::Host)
    }

    /// A tool that the model service runs. The JSON goes to it as it is.
    #[must_use]
    pub fn service(json: JsonMap) -> Self {
        let is_function = json.get("type").and_then(Value::as_str) == Some("function");
        let function = json.get("function").and_then(Value::as_object);
        let name = is_function
            .then(|| json.get("name").or_else(|| function?.get("name")))
            .flatten()
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let spec = ToolSpec::new(name, "", Value::Null);
        Self::from_parts(spec, ToolRunner::Service(Arc::new(json)))
    }

    /// Changes facts about the tool. The changed tool is another tool with the same code and the same counters.
    #[must_use]
    pub fn change(self, change: impl FnOnce(&mut ToolSpec)) -> Self {
        let mut inner = Arc::try_unwrap(self.0).unwrap_or_else(|shared| Inner::clone(&shared));
        change(&mut inner.spec);
        Self(Arc::new(inner))
    }

    /// A person must say yes before each call.
    #[must_use]
    pub fn needs_approval(self) -> Self {
        self.change(|spec| spec.needs_approval = true)
    }

    /// The tool never runs beside another tool of the same answer. Use it for work that needs an order.
    #[must_use]
    pub fn exclusive(self) -> Self {
        self.change(|spec| spec.execution = Execution::Exclusive)
    }

    /// Calls do not count for the limit of tool calls of a run.
    #[must_use]
    pub fn uncounted(self) -> Self {
        self.change(|spec| spec.counts = false)
    }

    /// Sets the most calls in the life of the tool.
    #[must_use]
    pub fn max_calls(self, limit: std::num::NonZeroU32) -> Self {
        self.change(|spec| spec.max_calls = Some(limit.get()))
    }

    /// Sets the most failed calls in the life of the tool.
    #[must_use]
    pub fn max_failures(self, limit: std::num::NonZeroU32) -> Self {
        self.change(|spec| spec.max_failures = Some(limit.get()))
    }

    /// Sets the free tag.
    #[must_use]
    pub fn with_kind(self, kind: impl Into<String>) -> Self {
        self.change(|spec| spec.kind = Some(kind.into()))
    }

    /// Adds JSON of the program. The model never sees it.
    #[must_use]
    pub fn with_property(self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.change(|spec| {
            spec.additional_properties.insert(key.into(), value.into());
        })
    }
}

impl ToolSpec {
    /// Facts with the usual values. The keys of the schema are sorted.
    pub fn new(name: impl Into<String>, description: impl Into<String>, schema: Value) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            parameters: Arc::new(canonical_schema(schema)),
            needs_approval: false,
            kind: None,
            execution: Execution::default(),
            counts: true,
            max_calls: None,
            max_failures: None,
            group: None,
            visibility: super::ToolVisibility::Always,
            effect: super::ToolEffect::Unknown,
            result_limit: None,
            additional_properties: JsonMap::new(),
        }
    }
}
