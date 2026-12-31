//! An agent as one tool.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{AgentStream, RunRequest, StopToken};
use agent_framework_hosting::{AgentState, Owner, Work};
use futures_util::StreamExt as _;
use rmcp::model::{CallToolResult, ErrorData, ListToolsResult, Tool};
use serde_json::{Value, json};

use crate::error::failed;
use crate::schema::Schema;
use crate::{mcp_from_run, mcp_to_run};

/// An agent as one tool of a server. A clone is the same tool.
///
/// It checks the arguments of a caller before it opens a session or runs the agent. It makes no server and no transport: use
/// [`AgentMcpServer`](crate::AgentMcpServer), or call [`list_tools`](Self::list_tools) and [`call_tool`](Self::call_tool) in a server
/// of the program.
#[derive(Clone)]
pub struct AgentMcpTool(Arc<Inner>);

struct Inner {
    state: AgentState,
    name: String,
    description: Option<String>,
    argument: String,
    options: Vec<String>,
    session: Option<String>,
    input_schema: Arc<JsonMap>,
    schema: Schema,
}

impl fmt::Debug for AgentMcpTool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgentMcpTool")
            .field("name", &self.0.name)
            .finish_non_exhaustive()
    }
}

/// Describes an [`AgentMcpTool`].
#[derive(Debug, Clone)]
#[must_use = "`build` makes the tool"]
pub struct AgentMcpToolBuilder {
    state: AgentState,
    name: Option<String>,
    description: Option<String>,
    argument: String,
    argument_description: Option<String>,
    parameters: Vec<(String, Value)>,
    options: Vec<(String, Value)>,
    required: BTreeSet<String>,
    session: Option<String>,
}

impl AgentMcpToolBuilder {
    /// The name of the tool. Without it the tool has the name of the agent, with `_` in place of signs that a name must not have.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// What the tool does. Without it the tool has the description of the agent.
    pub fn description(mut self, text: impl Into<String>) -> Self {
        self.description = Some(text.into());
        self
    }

    /// The name of the argument with the message for the agent. Without it: `task`.
    pub fn argument(mut self, name: impl Into<String>) -> Self {
        self.argument = name.into();
        self
    }

    /// What a caller writes into this argument.
    pub fn argument_description(mut self, text: impl Into<String>) -> Self {
        self.argument_description = Some(text.into());
        self
    }

    /// One more argument with its JSON schema. The agent does not get it.
    pub fn parameter(mut self, name: impl Into<String>, schema: Value) -> Self {
        self.parameters.push((name.into(), schema));
        self
    }

    /// An argument that becomes an option of the run, for example `max_tokens`. The schema says which values a caller may use.
    pub fn option_parameter(mut self, name: impl Into<String>, schema: Value) -> Self {
        self.options.push((name.into(), schema));
        self
    }

    /// The arguments that a caller must give.
    pub fn required<N: Into<String>>(mut self, names: impl IntoIterator<Item = N>) -> Self {
        self.required.extend(names.into_iter().map(Into::into));
        self
    }

    /// The parameter with the id of the conversation. A caller must give it. Without this setting each call is a new conversation.
    ///
    /// A caller chooses the id, so it finds only the sessions of its own [`Owner`].
    pub fn session_parameter(mut self, name: impl Into<String>) -> Self {
        self.session = Some(name.into());
        self
    }

    /// Makes the tool.
    ///
    /// # Errors
    ///
    /// Two arguments have the same name, a required one or the one of the session is not defined, a schema has a mistake, or neither the
    /// tool nor the agent has a name.
    pub fn build(self) -> Result<AgentMcpTool> {
        let wrong = |text: String| Error::new(ErrorKind::InvalidValue, text);
        let name = match (self.name, self.state.given_name()) {
            (Some(name), _) => name,
            (None, Some(agent)) => tool_name(agent),
            (None, None) => {
                let text = "MCP tool name requires either an override or an agent name.";
                return Err(wrong(text.into()));
            }
        };
        let mut required = self.required;
        if let Some(session) = &self.session {
            if !self.parameters.iter().any(|(name, _)| name == session) {
                let text = "session_id_parameter must name an additional parameter.";
                return Err(wrong(text.into()));
            }
            required.insert(session.clone());
        }
        let text = self.argument_description;
        let text = text.unwrap_or_else(|| format!("Task for {name}"));
        let mut names = vec![self.argument.clone()];
        let mut properties = JsonMap::new();
        let message = json!({"type": "string", "description": text});
        properties.insert(self.argument.clone(), message);
        let options = self.options.iter().map(|(name, _)| name.clone()).collect();
        for (name, schema) in self.parameters.into_iter().chain(self.options) {
            if name == self.argument {
                let text = "must not be repeated in additional parameters.";
                return Err(wrong(format!("Main argument '{name}' {text}")));
            }
            if properties.contains_key(&name) {
                let text =
                    "Additional parameters and chat option parameters must have distinct names.";
                return Err(wrong(text.into()));
            }
            if required.remove(&name) {
                names.push(name.clone());
            }
            properties.insert(name, schema);
        }
        // The argument with the message is always required.
        required.remove(&self.argument);
        if !required.is_empty() {
            let text = format!("Required parameters are not defined: {required:?}");
            return Err(wrong(text));
        }
        let mut schema = JsonMap::new();
        schema.insert("type".into(), "object".into());
        schema.insert("properties".into(), properties.into());
        schema.insert("required".into(), names.into());
        schema.insert("additionalProperties".into(), false.into());
        Ok(AgentMcpTool(Arc::new(Inner {
            state: self.state,
            name,
            description: self.description,
            argument: self.argument,
            options,
            session: self.session,
            schema: Schema::new(&schema)?,
            input_schema: Arc::new(schema),
        })))
    }
}

/// The name of an agent without the signs that the name of a tool must not have.
fn tool_name(agent: &str) -> String {
    let mut name = String::with_capacity(agent.len());
    for sign in agent.chars() {
        if sign.is_ascii_alphanumeric() || "_.-".contains(sign) {
            name.push(sign);
        } else if !name.ends_with('\0') {
            name.push('\0');
        }
    }
    let name = name.replace('\0', "_");
    let name = name.trim_matches('_');
    if name.is_empty() { "agent" } else { name }.to_owned()
}

impl AgentMcpTool {
    /// Describes a tool for this agent.
    pub fn builder(state: AgentState) -> AgentMcpToolBuilder {
        AgentMcpToolBuilder {
            state,
            name: None,
            description: None,
            argument: "task".into(),
            argument_description: None,
            parameters: Vec::new(),
            options: Vec::new(),
            required: BTreeSet::new(),
            session: None,
        }
    }

    /// The name of the tool.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.0.name
    }

    /// The agent and its sessions.
    #[must_use]
    pub fn state(&self) -> &AgentState {
        &self.0.state
    }

    /// The definition of the tool.
    ///
    /// # Errors
    ///
    /// The tool has no description of its own, and the factory of the agent failed.
    pub async fn definition(&self) -> Result<Tool> {
        mark_feature_used(features::HOSTING_MCP);
        let description = if let Some(own) = &self.0.description {
            own.clone()
        } else {
            let agent = self.0.state.agent().await?;
            let text = agent.info().description.as_deref();
            text.unwrap_or_default().to_owned()
        };
        let schema = Arc::clone(&self.0.input_schema);
        Ok(Tool::new(self.0.name.clone(), description, schema))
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

    /// The run that a call asks for. It does not check the schema: [`call_tool`](Self::call_tool) does.
    ///
    /// # Errors
    ///
    /// The message is missing, or an option has a wrong form.
    pub fn mcp_to_run(&self, arguments: Option<&JsonMap>) -> Result<RunRequest, ErrorData> {
        let options = self.0.options.iter().map(String::as_str);
        mcp_to_run(arguments, &self.0.argument, options)
    }

    /// The answer to `tools/call`.
    ///
    /// When the caller drops this future or stops the token, the run stops, and its session is saved. When the run fails, or when the
    /// agent asks a person something, the result is an error with a fixed text. The question stays open in the session.
    ///
    /// # Errors
    ///
    /// The tool has another name, or the arguments do not fit its schema. Then nothing ran and no session was opened. Or the agent
    /// failed with an [`ErrorData`], which is meant for the caller.
    pub async fn call_tool(
        &self,
        owner: &Owner,
        name: &str,
        arguments: Option<JsonMap>,
        stop: &StopToken,
    ) -> Result<CallToolResult, ErrorData> {
        mark_feature_used(features::HOSTING_MCP);
        if name != self.0.name {
            let text = format!("Unknown MCP tool: {name}");
            return Err(ErrorData::invalid_params(text, None));
        }
        let arguments = Value::Object(arguments.unwrap_or_default());
        self.0.schema.check(&arguments)?;
        let arguments = arguments.as_object();
        let request = self.mcp_to_run(arguments)?;
        let session = match &self.0.session {
            Some(name) => {
                let id = arguments.and_then(|arguments| arguments.get(name)?.as_str());
                Some(id.filter(|id| !id.is_empty()).ok_or_else(|| {
                    let text = format!("MCP tool argument '{name}' must be a non-empty string.");
                    ErrorData::invalid_params(text, None)
                })?)
            }
            None => None,
        };
        let end = self.run(owner, session, request, stop).await;
        end.or_else(|error| failed(name, &error))
    }

    async fn run(
        &self,
        owner: &Owner,
        session: Option<&str>,
        request: RunRequest,
        stop: &StopToken,
    ) -> Result<CallToolResult> {
        let state = &self.0.state;
        let agent = state.agent().await?;
        let session = match session {
            Some(id) => state.open(&state.key(owner, id)?, stop).await?,
            None => state.passing(owner)?,
        };
        // The run has a task of its own, so its tools can end in order when the caller goes away. It has also a token of its own: the
        // end of the work stops it, and the caller can use the other one again.
        let own = StopToken::new();
        let mut work = Work::start(own.clone(), |out| async move {
            let end = session.run(&*agent, request, &own, AgentStream::finish);
            out.send(end.await).await;
        });
        let end = tokio::select! {
            biased;
            end = work.next() => end,
            reason = stop.stopped() => {
                return Err(Error::new(ErrorKind::Cancelled, reason.as_str()));
            }
        };
        let nothing = || Error::new(ErrorKind::Agent, "the run gave no answer");
        let answer = end.ok_or_else(nothing)???;
        Ok(CallToolResult::success(mcp_from_run(&answer)?))
    }
}
