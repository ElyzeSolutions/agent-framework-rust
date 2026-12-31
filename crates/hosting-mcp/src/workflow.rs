//! A workflow as one tool.

use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{AgentResponse, Error, ErrorKind, JsonMap, Message, Result};
use agent_framework_core::{StopToken, schema_of};
use agent_framework_hosting::{WorkflowState, unless_stopped};
use agent_framework_workflows::{
    DataType, DataValue, Workflow, WorkflowData, WorkflowResult, WorkflowRun,
};
use rmcp::model::{CallToolResult, ContentBlock, ErrorData, ListToolsResult, Tool};
use schemars::JsonSchema;
use serde_json::{Value, json};

use crate::error::failed;
use crate::schema::{Schema, tool_name};
use crate::{mcp_from_messages, mcp_from_run};

/// A workflow as one tool of a server. A clone is the same tool.
///
/// The arguments of a caller become the input of the workflow, and its outputs are the result. Each call gets a new workflow and keeps
/// nothing: the tool saves no checkpoints. A workflow that asks a person something ends with an error, because a tool cannot ask.
///
/// ```
/// use agent_framework_core::types::Result;
/// use agent_framework_hosting::WorkflowState;
/// use agent_framework_hosting_mcp::WorkflowMcpTool;
///
/// fn tool(state: WorkflowState) -> Result<WorkflowMcpTool> {
///     // The workflow takes a text, and a caller writes it into the argument `text`.
///     WorkflowMcpTool::builder::<String>(state).name("shout").argument("text").build()
/// }
/// ```
#[derive(Clone)]
pub struct WorkflowMcpTool(Arc<Inner>);

/// Reads the input and makes the run.
type Begin = fn(&Workflow, Value) -> serde_json::Result<WorkflowRun>;

struct Inner {
    state: WorkflowState,
    name: String,
    description: Option<String>,
    /// The argument with the input, when the input itself is no object.
    argument: Option<String>,
    input: DataType,
    begin: Begin,
    input_schema: Arc<JsonMap>,
    schema: Schema,
}

impl fmt::Debug for WorkflowMcpTool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WorkflowMcpTool")
            .field("name", &self.0.name)
            .finish_non_exhaustive()
    }
}

/// Describes a [`WorkflowMcpTool`] of a workflow with the input `I`.
#[derive(Debug, Clone)]
#[must_use = "`build` makes the tool"]
pub struct WorkflowMcpToolBuilder<I> {
    state: WorkflowState,
    name: Option<String>,
    description: Option<String>,
    argument: String,
    input: PhantomData<fn(I)>,
}

impl<I: WorkflowData + JsonSchema> WorkflowMcpToolBuilder<I> {
    /// The name of the tool. Without it the tool has the name of the [`WorkflowState`], with `_` in place of signs that a name must not
    /// have.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// What the tool does. Without it the tool has the description of the workflow.
    pub fn description(mut self, text: impl Into<String>) -> Self {
        self.description = Some(text.into());
        self
    }

    /// The name of the argument with the input, when the input is no object. Without it: `input`.
    pub fn argument(mut self, name: impl Into<String>) -> Self {
        self.argument = name.into();
        self
    }

    /// Makes the tool.
    ///
    /// # Errors
    ///
    /// The schema of the input has a mistake.
    pub fn build(self) -> Result<WorkflowMcpTool> {
        let (schema, argument) = match schema_of::<I>() {
            Value::Object(schema) if schema.get("type").is_some_and(|kind| kind == "object") => {
                (schema, None)
            }
            other => (wrapped(other, &self.argument), Some(self.argument)),
        };
        let name = self.name;
        Ok(WorkflowMcpTool(Arc::new(Inner {
            name: name.unwrap_or_else(|| tool_name(self.state.name(), "workflow")),
            state: self.state,
            description: self.description,
            argument,
            input: I::data_type(),
            begin: |workflow, input| Ok(workflow.run(serde_json::from_value::<I>(input)?)),
            schema: Schema::new(&schema)?,
            input_schema: Arc::new(schema),
        })))
    }
}

/// The schema of an object with this input as its only field.
fn wrapped(mut input: Value, argument: &str) -> JsonMap {
    // References such as `#/$defs/..` start at the root, so the definitions go there. A schema with an id of its own is a root itself.
    let id = input.get("$id").and_then(Value::as_str);
    let has_own_root = id.is_some_and(|id| !matches!(id, "" | "#"));
    let definitions = match input.as_object_mut() {
        Some(fields) if !has_own_root => fields.remove("$defs"),
        _ => None,
    };
    // The title is the name of the Rust type, and the argument has a name already.
    if let Some(fields) = input.as_object_mut() {
        fields.remove("title");
    }
    let mut properties = JsonMap::new();
    properties.insert(argument.to_owned(), input);
    let mut schema = JsonMap::new();
    schema.insert("type".into(), "object".into());
    schema.insert("properties".into(), properties.into());
    schema.insert("required".into(), json!([argument]));
    schema.insert("additionalProperties".into(), false.into());
    if let Some(definitions) = definitions {
        schema.insert("$defs".into(), definitions);
    }
    schema
}

impl WorkflowMcpTool {
    /// Describes a tool for this workflow. `I` is the input that its first executor takes.
    pub fn builder<I: WorkflowData + JsonSchema>(
        state: WorkflowState,
    ) -> WorkflowMcpToolBuilder<I> {
        WorkflowMcpToolBuilder {
            state,
            name: None,
            description: None,
            argument: "input".into(),
            input: PhantomData,
        }
    }

    /// The name of the tool.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.0.name
    }

    /// The workflow.
    #[must_use]
    pub fn state(&self) -> &WorkflowState {
        &self.0.state
    }

    async fn workflow(&self) -> Result<Workflow> {
        let workflow = self.0.state.workflow().await?;
        let mut inputs = workflow.input_types().into_iter();
        if inputs.any(|one| self.0.input.fits(&one)) {
            return Ok(workflow);
        }
        let text =
            "The first executor of the workflow does not take the input type of its MCP tool.";
        // The caller learns nothing about it, so the author reads it here.
        // Safe in a log: `text` is written above.
        tracing::error!("{text}");
        Err(Error::new(ErrorKind::InvalidValue, text))
    }

    /// The definition of the tool.
    ///
    /// # Errors
    ///
    /// The workflow cannot be built, or it takes another input.
    pub async fn definition(&self) -> Result<Tool> {
        mark_feature_used(features::HOSTING_MCP);
        let workflow = self.workflow().await?;
        let own = self.0.description.as_deref();
        let description = own.or(workflow.description()).unwrap_or_default();
        let schema = Arc::clone(&self.0.input_schema);
        let name = self.0.name.clone();
        Ok(Tool::new(name, description.to_owned(), schema))
    }

    /// The answer to `tools/list` of a server with only this tool.
    ///
    /// # Errors
    ///
    /// The same as [`definition`](Self::definition).
    pub async fn list_tools(&self) -> Result<ListToolsResult> {
        let tools = vec![self.definition().await?];
        Ok(ListToolsResult::with_all_items(tools))
    }

    /// The answer to `tools/call`.
    ///
    /// When the caller drops this future or stops the token, the workflow stops. When it fails, or when it asks a person something, the
    /// result is an error with a fixed text.
    ///
    /// # Errors
    ///
    /// The tool has another name, or the arguments do not fit its schema. Then nothing ran. Or the workflow failed with an
    /// [`ErrorData`], which is meant for the caller.
    pub async fn call_tool(
        &self,
        name: &str,
        arguments: Option<JsonMap>,
        stop: &StopToken,
    ) -> Result<CallToolResult, ErrorData> {
        mark_feature_used(features::HOSTING_MCP);
        if name != self.0.name {
            let text = format!("Unknown MCP tool: {name}");
            return Err(ErrorData::invalid_params(text, None));
        }
        let mut arguments = Value::Object(arguments.unwrap_or_default());
        self.0.schema.check(&arguments)?;
        let input = match &self.0.argument {
            // The schema says that it is there.
            Some(name) => arguments.get_mut(name).map_or_default(Value::take),
            None => arguments,
        };
        let workflow = match unless_stopped(stop, self.workflow()).await {
            Ok(workflow) => workflow,
            Err(error) => return failed(name, &error),
        };
        let run = (self.0.begin)(&workflow, input).map_err(|_| {
            // The reason can have a part of the input, and a caller can log it.
            let text = "The MCP tool arguments do not have the form of the input.";
            ErrorData::invalid_params(text, None)
        })?;
        let end = match run.stop(stop).await {
            Ok(result) if !result.requests().is_empty() => {
                tracing::warn!("MCP tool stopped, its workflow asked a person (tool={name}).");
                let text = format!(
                    "Error executing tool {name}: the workflow requires external input, which this tool does not support."
                );
                return Ok(CallToolResult::error(vec![ContentBlock::text(text)]));
            }
            Ok(result) => mcp_from_workflow(&result),
            Err(error) => Err(error),
        };
        match end {
            Ok(blocks) => Ok(CallToolResult::success(blocks)),
            Err(error) => failed(name, &error),
        }
    }
}

/// The outputs of a workflow as the content of a result, in their order.
///
/// Answers of agents and messages have the rules of [`mcp_from_messages`]. A text stays a text, and each other output is JSON.
///
/// # Errors
///
/// The workflow waits for an answer of a person: the result of a tool cannot ask. Or an output has no form in JSON.
pub fn mcp_from_workflow(result: &WorkflowResult) -> Result<Vec<ContentBlock>> {
    if !result.requests().is_empty() {
        let text = "The workflow requires external input. An MCP tool does not manage human-in-the-loop continuation; handle it in the \
                    application contract.";
        return Err(Error::new(ErrorKind::UserInputRequired, text));
    }
    let mut blocks = Vec::new();
    for output in result.output_values() {
        if let Some(answer) = exact::<AgentResponse>(output) {
            blocks.extend(mcp_from_run(&answer)?);
        } else if let Some(message) = exact::<Message>(output) {
            blocks.extend(mcp_from_messages(&[message])?);
        } else if let Some(messages) = exact::<Vec<Message>>(output) {
            blocks.extend(mcp_from_messages(&messages)?);
        } else {
            blocks.push(ContentBlock::text(match output.to_json()? {
                Value::String(text) => text,
                other => other.to_string(),
            }));
        }
    }
    Ok(blocks)
}

/// The value when it has this type. JSON of the program has none, also when it looks like a message.
fn exact<T: WorkflowData>(value: &DataValue) -> Option<T> {
    (*value.data_type() == T::data_type()).then(|| value.get())?
}
