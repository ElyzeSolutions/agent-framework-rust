//! Makes tools.

use std::collections::BTreeSet;
use std::sync::Arc;

use agent_framework_types::JsonMap;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::function::{Function, Parsed, on_own_thread};
use super::schema::is_canonical;
use super::{
    Execution, Inner, IntoToolOutput, Tool, ToolBody, ToolContext, ToolRunner, ToolSpec,
    canonical_schema,
};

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
        let schema = super::schema_of::<A>();
        Self::from_body(name, description, schema, Function::new(run, true))
    }

    /// The same as [`Tool::new`] for a function that blocks its thread. It runs on a thread for such work, so it does not stop other
    /// runs. When a run ends early, such a function still works to its end.
    #[cfg(feature = "schema")]
    pub fn new_blocking<A, F, O>(
        name: impl Into<String>,
        description: impl Into<String>,
        run: F,
    ) -> Self
    where
        A: DeserializeOwned + schemars::JsonSchema + Send + 'static,
        F: Fn(A) -> O + Send + Sync + 'static,
        O: IntoToolOutput + Send + 'static,
    {
        Self::with_context(name, description, on_own_thread(run))
    }

    /// A tool with a JSON schema that the program wrote. Use [`JsonMap`] as the type of the arguments when there is no Rust type.
    ///
    /// The arguments pass [`ToolSpec::check`], and then serde reads them. When serde wants a whole number inside of an object or a list
    /// and the schema wants it too, `3.0` becomes `3` there. A text never becomes a number.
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
        Self::from_body(name, description, schema, Function::new(run, false))
    }

    /// The same as [`Tool::with_schema`] for a function that blocks its thread, see [`Tool::new_blocking`].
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
        Self::with_schema(name, description, schema, on_own_thread(run))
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
        let own = json.get("name").filter(|_| is_function);
        let inner = || json.get("function")?.get("name")?.as_str();
        let name = own.and_then(Value::as_str).or_else(inner);
        let name = name.unwrap_or_default().to_owned();
        let spec = ToolSpec::new(name, "", Value::Null);
        Self::from_parts(spec, ToolRunner::Service(Arc::new(json)))
    }

    /// Gives the tool its code, for example after [`Tool::from_json`]. The facts, the schema and the counters stay.
    #[must_use]
    pub fn with_function<A, F, B>(self, run: F) -> Self
    where
        A: DeserializeOwned + Send + 'static,
        F: Fn(A, ToolContext) -> B + Send + Sync + 'static,
        B: Future<Output: IntoToolOutput> + Send + 'static,
    {
        let body: Arc<dyn ToolBody> = Arc::new(Function::new(run, false));
        self.change_inner(|inner| inner.runner = ToolRunner::Local(body))
    }

    /// Turns the plain value of the tool into something else before the model sees it, for example to hide a part of it.
    ///
    /// When the parser fails, the call fails. The value of the tool never takes its place. A tool without code here does not change.
    #[must_use]
    pub fn with_result_parser<P, O>(self, parse: P) -> Self
    where
        P: Fn(Value) -> O + Send + Sync + 'static,
        O: IntoToolOutput + 'static,
    {
        self.change_inner(|inner| {
            if let ToolRunner::Local(body) = &inner.runner {
                let body = Arc::clone(body);
                inner.runner = ToolRunner::Local(Arc::new(Parsed { body, parse }));
            }
        })
    }

    /// Changes facts about the tool. The changed tool is another tool with the same code and the same counters.
    #[must_use]
    pub fn change(self, change: impl FnOnce(&mut ToolSpec)) -> Self {
        self.change_inner(|inner| {
            change(&mut inner.spec);
            inner.spec.sort_parameters();
        })
    }

    fn change_inner(self, change: impl FnOnce(&mut Inner)) -> Self {
        let mut inner = Arc::try_unwrap(self.0).unwrap_or_else(|shared| Inner::clone(&shared));
        change(&mut inner);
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

    /// Runs at once, also when another call of the same answer waits for the host. The usual tool waits with it, so that the results
    /// come together. Use it for work that the person must see now. A call that waits for a person still holds it back.
    #[must_use]
    pub fn immediate(self) -> Self {
        self.change(|spec| spec.is_immediate = true)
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
            is_immediate: false,
            counts: true,
            max_calls: None,
            max_failures: None,
            group: None,
            visibility: super::ToolVisibility::Always,
            effect: super::ToolEffect::Unknown,
            result_limit: None,
            forced_arguments: BTreeSet::new(),
            additional_properties: JsonMap::new(),
        }
    }

    /// The fields are public, so a program can bring a schema in another order.
    pub(super) fn sort_parameters(&mut self) {
        if !is_canonical(&self.parameters) {
            self.parameters = Arc::new(canonical_schema(self.parameters.as_ref().clone()));
        }
    }
}
