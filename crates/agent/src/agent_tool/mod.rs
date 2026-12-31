//! An agent as a tool of another agent.

mod run;
mod state;

use std::sync::Arc;

use agent_framework_core::types::{AgentResponseUpdate, Error, ErrorKind, Result};
use agent_framework_core::{Agent, BoxFuture, Tool, ToolContext, ToolRunner, ToolSpec};
use serde_json::json;

use run::Delegate;
pub use run::child_values;

type OnUpdate =
    Arc<dyn Fn(AgentResponseUpdate, Arc<ToolContext>) -> BoxFuture<'static, ()> + Send + Sync>;

/// Makes a tool of an agent, so that another agent can give work to it.
///
/// The agent gets one text, and the tool gives the text of its answer. It also gets the values of the run and hears of its stop.
///
/// **Sessions.** Each call has a new session of its own. With [`AgentTool::shares_session`] the agent works with a copy of the state of
/// the outer session, and its changes go back at the end of the call, also after an error. The agent gets the values of the program
/// only: what the framework and the outer agent keep there stays with the outer agent. That is its conversation, results and messages
/// of an interrupted run, approvals, limits and handles of a model service.
///
/// The copy has the id of the outer session. When both agents write to one store outside of the session, give each its own place there.
/// An inner agent that must remember its calls gets a history with its own id.
///
/// **Approvals.** Nobody can answer an approval that the inner agent asks for, so the call fails then. Let the inner agent decide
/// with a rule, or put the approval on this tool with [`AgentTool::needs_approval`]. Another question for a person, for example for a
/// consent, goes to the caller of the outer run.
///
/// ```
/// use agent_framework_agent::ChatAgent;
/// use agent_framework_core::{ChatClient, types::Result};
///
/// # fn example(client: impl ChatClient + Clone + 'static) -> Result<ChatAgent> {
/// let expert = ChatAgent::builder(client.clone()).name("travel expert").build()?;
/// let tool = expert.as_tool().description("Plans a trip.").build()?;
/// assert_eq!(tool.name(), "travel_expert");
/// ChatAgent::builder(client).tools(tool).build()
/// # }
/// ```
#[derive(Clone)]
#[must_use = "`build` makes the tool"]
pub struct AgentTool {
    agent: Arc<dyn Agent>,
    name: Option<String>,
    description: Option<String>,
    argument: String,
    argument_description: Option<String>,
    needs_approval: bool,
    shares_session: bool,
    on_update: Option<OnUpdate>,
}

impl AgentTool {
    /// Starts with this agent.
    pub fn new(agent: impl Agent + 'static) -> Self {
        Self::of(Arc::new(agent))
    }

    /// Starts with an agent that other parts use too.
    pub fn of(agent: Arc<dyn Agent>) -> Self {
        Self {
            agent,
            name: None,
            description: None,
            argument: "task".to_owned(),
            argument_description: None,
            needs_approval: false,
            shares_session: false,
            on_update: None,
        }
    }

    /// Sets the name of the tool. Without it, it is the name of the agent with `_` for each letter that a tool cannot have.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Sets the description for the model. Without it, it is the one of the agent.
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Sets the name of the only argument. It is `task` without it.
    pub fn argument(mut self, name: impl Into<String>) -> Self {
        self.argument = name.into();
        self
    }

    /// Sets the description of the argument.
    pub fn argument_description(mut self, description: impl Into<String>) -> Self {
        self.argument_description = Some(description.into());
        self
    }

    /// A person must say yes before the agent starts.
    pub fn needs_approval(mut self) -> Self {
        self.needs_approval = true;
        self
    }

    /// Lets the agent work with the state of the outer session.
    pub fn shares_session(mut self) -> Self {
        self.shares_session = true;
        self
    }

    /// Shows the updates of the inner agent to the program, one after the other. The agent waits for each call.
    pub fn on_update<F, W>(mut self, show: F) -> Self
    where
        F: Fn(AgentResponseUpdate, Arc<ToolContext>) -> W + Send + Sync + 'static,
        W: Future<Output = ()> + Send + 'static,
    {
        self.on_update = Some(Arc::new(move |update, context| {
            Box::pin(show(update, context))
        }));
        self
    }

    /// Makes the tool.
    ///
    /// # Errors
    ///
    /// Neither the tool nor the agent has a name.
    pub fn build(self) -> Result<Tool> {
        let info = self.agent.info();
        let given = self.name.filter(|name| !name.is_empty());
        let name = given.or_else(|| info.name.as_deref().map(tool_name));
        let name = name.ok_or_else(|| {
            let text = "Agent tool name cannot be None. Either provide a name parameter or set the agent's name.";
            Error::new(ErrorKind::InvalidValue, text)
        })?;
        let given = self.description.filter(|text| !text.is_empty());
        let description = given.or_else(|| info.description.as_deref().map(str::to_owned));
        let argument = self.argument_description;
        let argument = argument.unwrap_or_else(|| format!("Task for {name}"));
        let schema = json!({
            "type": "object",
            "properties": {&self.argument: {"type": "string", "description": argument}},
            "required": [&self.argument],
            "additionalProperties": false,
        });
        let mut spec = ToolSpec::new(name.clone(), description.unwrap_or_default(), schema);
        spec.needs_approval = self.needs_approval;
        let body = Delegate {
            agent: self.agent,
            name,
            argument: self.argument,
            shares_session: self.shares_session,
            on_update: self.on_update,
        };
        Ok(Tool::from_parts(spec, ToolRunner::Local(Arc::new(body))))
    }
}

/// A name that each model service accepts for a tool.
fn tool_name(agent: &str) -> String {
    let words = agent.split(|letter: char| !letter.is_ascii_alphanumeric());
    let words: Vec<_> = words.filter(|word| !word.is_empty()).collect();
    let mut name = words.join("_");
    if name.is_empty() {
        name.push_str("agent");
    }
    if name.starts_with(|letter: char| letter.is_ascii_digit()) {
        name.insert(0, '_');
    }
    name
}
