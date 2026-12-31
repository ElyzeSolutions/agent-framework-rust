//! A script in code.

use std::fmt;

use agent_framework_core::types::{Content, Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{BoxFuture, IntoToolOutput, Tool, ToolContext, ToolError};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::{ArgumentParser, SkillScript};
use crate::Skill;
use crate::frontmatter::invalid;

/// A script in code: an async function with typed arguments.
///
/// The check of the arguments is the one of a tool. So a missing name, an unknown name and a wrong type are errors, and the function
/// does not run.
#[derive(Clone)]
pub struct InlineSkillScript {
    /// Holds the name, the function and the schema for the check.
    tool: Tool,
    description: Option<String>,
    /// The schema for the text of the skill. None when there is nothing to write.
    advertised: Option<Value>,
    parser: Option<ArgumentParser>,
}

impl InlineSkillScript {
    /// A script of an async function. The schema comes from the type of the arguments.
    ///
    /// ```
    /// # #[cfg(feature = "schema")] {
    /// use agent_framework_skills::InlineSkillScript;
    ///
    /// #[derive(serde::Deserialize, schemars::JsonSchema)]
    /// struct Miles {
    ///     value: f64,
    /// }
    ///
    /// let convert = InlineSkillScript::new("convert", async |miles: Miles| {
    ///     format!("{} km", miles.value * 1.609)
    /// })?;
    /// # }
    /// # Ok::<(), agent_framework_core::types::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// The name is blank.
    #[cfg(feature = "schema")]
    pub fn new<A, F, B>(name: impl Into<String>, run: F) -> Result<Self>
    where
        A: DeserializeOwned + schemars::JsonSchema + Send + 'static,
        F: Fn(A) -> B + Send + Sync + 'static,
        B: Future<Output: IntoToolOutput> + Send + 'static,
    {
        Self::with_context(name, move |arguments: A, _| run(arguments))
    }

    /// The same as [`new`](Self::new), and the function also gets the context of the tool call: the session and the values of the
    /// program.
    ///
    /// # Errors
    ///
    /// The name is blank.
    #[cfg(feature = "schema")]
    pub fn with_context<A, F, B>(name: impl Into<String>, run: F) -> Result<Self>
    where
        A: DeserializeOwned + schemars::JsonSchema + Send + 'static,
        F: Fn(A, ToolContext) -> B + Send + Sync + 'static,
        B: Future<Output: IntoToolOutput> + Send + 'static,
    {
        Self::with_schema(name, agent_framework_core::schema_of::<A>(), run)
    }

    /// A script with a JSON schema that the program wrote.
    ///
    /// An argument that the schema does not name is an error, unless the schema says `"additionalProperties": true`.
    ///
    /// # Errors
    ///
    /// The name is blank.
    pub fn with_schema<A, F, B>(name: impl Into<String>, schema: Value, run: F) -> Result<Self>
    where
        A: DeserializeOwned + Send + 'static,
        F: Fn(A, ToolContext) -> B + Send + Sync + 'static,
        B: Future<Output: IntoToolOutput> + Send + 'static,
    {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(invalid("Script name cannot be empty."));
        }
        let tool = Tool::with_schema(name, "", close(schema.clone()), run);
        let has_names = schema
            .get("properties")
            .and_then(Value::as_object)
            .is_some_and(|names| !names.is_empty());
        Ok(Self {
            tool,
            description: None,
            advertised: has_names.then_some(schema),
            parser: None,
        })
    }

    /// A script without arguments.
    ///
    /// # Errors
    ///
    /// The name is blank.
    pub fn without_arguments<F, B>(name: impl Into<String>, run: F) -> Result<Self>
    where
        F: Fn(ToolContext) -> B + Send + Sync + 'static,
        B: Future<Output: IntoToolOutput> + Send + 'static,
    {
        let schema = json!({"type": "object", "properties": {}});
        Self::with_schema(name, schema, move |_: JsonMap, context| run(context))
    }

    /// Says what the script does.
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Repairs the arguments of the model before the check.
    #[must_use]
    pub fn with_argument_parser(mut self, parser: ArgumentParser) -> Self {
        self.parser = Some(parser);
        self
    }

    /// Gives the script a parser when it has none.
    pub(crate) fn or_parser(mut self, parser: Option<&ArgumentParser>) -> Self {
        self.parser = self.parser.or_else(|| parser.cloned());
        self
    }

    /// Brings what the model wrote into named arguments.
    fn named_arguments(&self, arguments: Value) -> Result<JsonMap, ToolError> {
        let arguments = match &self.parser {
            Some(parser) => parser.parse(arguments)?,
            None => arguments,
        };
        let name = self.name();
        let text = match arguments {
            Value::Object(arguments) => return Ok(arguments),
            Value::Null => return Ok(JsonMap::new()),
            Value::Array(_) => format!(
                "Inline script '{name}' requires keyword arguments (dict), but received a list. Array-style arguments are only \
                 supported for file-based scripts."
            ),
            Value::String(_) => format!(
                "Inline script '{name}' received string arguments that were not converted to a dict. Configure an \
                 'argument_parser' to convert string-encoded arguments into named keyword arguments."
            ),
            Value::Number(_) => no_names(name, "number"),
            Value::Bool(_) => no_names(name, "boolean"),
        };
        Err(ToolError::Failed(Error::new(ErrorKind::InvalidType, text)))
    }
}

/// The text for a value that no parser is made for.
fn no_names(script: &str, kind: &str) -> String {
    format!("Inline script '{script}' requires keyword arguments (dict), but received a {kind}.")
}

/// Refuses names that the schema does not have. A lost argument would be a silent error of the model.
fn close(mut schema: Value) -> Value {
    const OPEN: [&str; 5] = ["additionalProperties", "$ref", "allOf", "anyOf", "oneOf"];
    if let Value::Object(map) = &mut schema
        && !OPEN.iter().any(|key| map.contains_key(*key))
    {
        map.insert("additionalProperties".to_owned(), Value::Bool(false));
    }
    schema
}

/// Wrong arguments of a script are a failure of the tool `run_skill_script`: the arguments of that tool itself were correct.
fn as_failure(error: ToolError) -> ToolError {
    match error {
        ToolError::InvalidArguments(error) => {
            let text = error.detail.clone();
            ToolError::Failed(Error::new(ErrorKind::InvalidArguments, text).with_detail(error))
        }
        other => other,
    }
}

impl SkillScript for InlineSkillScript {
    fn name(&self) -> &str {
        self.tool.name()
    }

    fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    fn parameters_schema(&self) -> Option<&Value> {
        self.advertised.as_ref()
    }

    fn run<'a>(
        &'a self,
        _skill: &'a dyn Skill,
        arguments: Value,
        context: ToolContext,
    ) -> BoxFuture<'a, Result<Vec<Content>, ToolError>> {
        Box::pin(async move {
            let arguments = self.named_arguments(arguments)?;
            let output = self.tool.invoke(arguments, context).await;
            output.map_err(as_failure)
        })
    }
}

impl fmt::Debug for InlineSkillScript {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "InlineSkillScript({})", self.name())
    }
}
