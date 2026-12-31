//! Agents that give the conversation to each other.

mod executor;
mod share;
mod tool;
mod types;

use std::borrow::Borrow;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::telemetry::features;
use agent_framework_core::types::Result;
use agent_framework_core::{Agent as _, ChatOptions, Tool};
use agent_framework_workflows::{Conversation, Executor, Memory, Workflow};
use tracing::warn;

pub use tool::handoff_tool_name;
pub use types::{
    AutonomousMode, HANDOFF_INSTRUCTIONS, HANDOFF_SENT, HandoffAgentUserRequest, HandoffSentEvent,
    SharedToolCalls,
};

use crate::conversation::{Termination, termination_settings};
use crate::settings::{Settings, Usual, shared_settings};
use crate::{ParticipantName, invalid};
use executor::{Rules, Talk};
use tool::handoff_tool;

const DEFAULT_HANDOFFS: usize = 50;

/// The agents that one agent can choose, with the description of the program.
type Targets = BTreeMap<ParticipantName, Option<String>>;

/// Builds a workflow in which one agent at a time has the conversation. It answers the person, or gives the conversation to another
/// agent with a tool.
///
/// The tool has the name `handoff_to_<name of the agent>`. Without [`HandoffBuilder::handoff`], each agent can choose each other one. After
/// an answer without a handoff, the workflow asks the person with a [`HandoffAgentUserRequest`]. The answers of all agents are outputs of
/// the workflow, in the order of the conversation.
///
/// All agents hear what the person and the other agents say, but only the texts. Calls of tools and thoughts stay with the agent that
/// made them, see [`HandoffBuilder::shared_tool_calls`].
///
/// The conversation ends when the termination condition is met, or when the answer of the person is an empty list. After 50 handoffs
/// without a message of the person, the workflow asks the person.
///
/// Each agent must save its history after each model call ([`ChatAgentBuilder::save_each_call`]), because a handoff ends a run in the
/// middle of a tool call. The builder works with copies, so the agents stay as they are.
///
/// [`ChatAgentBuilder::save_each_call`]: agent_framework_agent::ChatAgentBuilder::save_each_call
///
/// ```
/// # use agent_framework_agent::ChatAgent;
/// # use agent_framework_core::types::Result;
/// # use agent_framework_orchestrations::HandoffBuilder;
/// # use agent_framework_workflows::Workflow;
/// # fn example(triage: ChatAgent, refund: ChatAgent, order: ChatAgent) -> Result<Workflow> {
/// HandoffBuilder::new([&triage, &refund, &order])
///     .start_agent(&triage)
///     .handoff(&triage, [&refund, &order])
///     .handoff(&refund, [&triage])
///     .termination_condition(|messages| messages.iter().any(|one| one.text().contains("goodbye")))
///     .build()
/// # }
/// ```
#[derive(Clone)]
#[must_use]
pub struct HandoffBuilder {
    participants: Vec<ChatAgent>,
    start: Option<ParticipantName>,
    handoffs: BTreeMap<ParticipantName, Targets>,
    returns_to_start: bool,
    autonomous: Option<AutonomousMode>,
    max_handoffs: Option<usize>,
    instructions: Option<String>,
    shared_calls: SharedToolCalls,
    termination: Termination,
    settings: Settings,
}

shared_settings!(HandoffBuilder);
termination_settings!(HandoffBuilder);

impl HandoffBuilder {
    /// Starts with these agents. Only a [`ChatAgent`] can take part, because each one gets more tools.
    pub fn new<A: Borrow<ChatAgent>>(participants: impl IntoIterator<Item = A>) -> Self {
        let participants = participants.into_iter();
        Self {
            participants: participants.map(|one| one.borrow().clone()).collect(),
            start: None,
            handoffs: BTreeMap::new(),
            returns_to_start: false,
            autonomous: None,
            max_handoffs: Some(DEFAULT_HANDOFFS),
            instructions: None,
            shared_calls: SharedToolCalls::None,
            termination: Termination::default(),
            settings: Settings::default(),
        }
    }

    /// The agent that gets the first message. There must be one.
    pub fn start_agent(mut self, agent: impl Into<ParticipantName>) -> Self {
        self.start = Some(agent.into());
        self
    }

    /// Lets an agent give the conversation to these agents. The model reads the description of each one.
    ///
    /// Call it again for more. Without any call, each agent can choose each other one.
    pub fn handoff<N: Into<ParticipantName>>(
        mut self,
        source: impl Into<ParticipantName>,
        targets: impl IntoIterator<Item = N>,
    ) -> Self {
        let source = source.into();
        for target in targets {
            self.add(&source, target.into(), None);
        }
        self
    }

    /// The same for one agent, and the model reads this text about it, for example when to choose it.
    pub fn handoff_when(
        mut self,
        source: impl Into<ParticipantName>,
        target: impl Into<ParticipantName>,
        description: impl Into<String>,
    ) -> Self {
        self.add(&source.into(), target.into(), Some(description.into()));
        self
    }

    fn add(
        &mut self,
        source: &ParticipantName,
        target: ParticipantName,
        description: Option<String>,
    ) {
        let targets = self.handoffs.entry(source.clone()).or_default();
        if targets.contains_key(&target) {
            // Safe in a log: `source` and `target` are names that the author of the program gave.
            warn!(%source, %target, "this handoff is already there; the new one replaces it");
        }
        targets.insert(target, description);
    }

    /// Who gets the answer of the person: the agent that asked (`true`, the default), or the start agent, which can choose again.
    pub const fn return_to_previous(mut self, enabled: bool) -> Self {
        self.returns_to_start = !enabled;
        self
    }

    /// Lets agents go on without a person.
    pub fn autonomous_mode(mut self, mode: AutonomousMode) -> Self {
        self.autonomous = Some(mode);
        self
    }

    /// The most handoffs without a message of the person. Then the workflow asks the person, so two agents cannot give the conversation
    /// to each other for ever. The default is 50. With `None`, there is no limit.
    pub fn max_handoffs(mut self, handoffs: impl Into<Option<usize>>) -> Self {
        self.max_handoffs = handoffs.into();
        self
    }

    /// Adds these instructions to each agent that can give the conversation away, for example [`HANDOFF_INSTRUCTIONS`].
    pub fn handoff_instructions(mut self, instructions: impl Into<String>) -> Self {
        self.instructions = Some(instructions.into());
        self
    }

    /// Shows the other agents also which tools an agent used, and their results. Without this call, they see only texts.
    pub const fn shared_tool_calls(mut self, calls: SharedToolCalls) -> Self {
        self.shared_calls = calls;
        self
    }

    /// Makes the workflow. Each call makes a new one, and its agents start with new sessions.
    ///
    /// # Errors
    ///
    /// There are no agents, two have the same name, an agent does not save after each model call, there is no start agent, a setting names
    /// an agent that is not there, or a tool for a handoff has the name of another tool.
    pub fn build(&self) -> Result<Workflow> {
        let names = self.names()?;
        let handoffs = self.targets(&names);
        let Some(start) = &self.start else {
            return Err(invalid(
                "Must call start_agent(...) before building the workflow.",
            ));
        };
        let agents = names.iter().zip(&self.participants);
        let executors = agents.map(|(name, agent)| {
            let targets = handoffs.get(name);
            self.executor(name, agent, targets.unwrap_or(&Targets::new()))
        });
        let executors = executors.collect::<Result<Vec<_>>>()?;
        let mut settings = self.settings.clone();
        // Each handoff is one round of the workflow. The limit of the handoffs must come first.
        let rounds = self
            .max_handoffs
            .map_or(usize::MAX, |handoffs| handoffs.saturating_add(10).max(100));
        settings.max_iterations.get_or_insert(rounds);
        let mut all = executors.iter();
        let first = all.find(|one| one.id() == start.as_str());
        let first = first.ok_or_else(|| unknown("Start", start))?;
        let kind = (
            features::ORCHESTRATION_HANDOFF,
            "Handoff",
            Conversation::Kept,
        );
        let mut builder = settings.start(kind, first, &executors, Usual::All, &[])?;
        for one in &executors {
            let others = executors.iter().filter(|other| other.id() != one.id());
            for other in others {
                builder = builder.edge(one, other);
            }
        }
        builder.build()
    }

    /// Looks at the agents and at the names in the settings.
    fn names(&self) -> Result<Vec<ParticipantName>> {
        if self.participants.is_empty() {
            return Err(invalid("participants cannot be empty"));
        }
        let names: Vec<_> = self.participants.iter().map(name_of).collect();
        let mut known = BTreeSet::new();
        for name in &names {
            if !known.insert(name) {
                let text = format!("Duplicate participant name '{name}' detected");
                return Err(invalid(text));
            }
        }
        let agents = self.participants.iter().zip(&names);
        let missing = agents.filter(|(agent, _)| !agent.saves_each_call());
        let missing: Vec<_> = missing.map(|(_, name)| name.as_str()).collect();
        if !missing.is_empty() {
            let text = format!(
                "Handoff workflows require all participant agents to save their history after each model call. The following agents are \
                 missing this setting: {}. Call save_each_call(true) when you build each agent. A handoff ends a run in the middle of a \
                 tool call, and the history of the agent must stay the same as the one of the service.",
                missing.join(", ")
            );
            return Err(invalid(text));
        }
        let find = |kind, name| {
            if known.contains(name) {
                return Ok(());
            }
            Err(unknown(kind, name))
        };
        for (source, targets) in &self.handoffs {
            find("Source", source)?;
            targets.keys().try_for_each(|name| find("Target", name))?;
        }
        if let Some(mode) = &self.autonomous {
            let named = mode.only.iter().chain(mode.prompts.keys());
            let mut named = named.chain(mode.limits.keys());
            named.try_for_each(|name| find("Autonomous", name))?;
        }
        Ok(names)
    }

    /// The handoffs of the program, or each agent to each other one.
    fn targets(&self, names: &[ParticipantName]) -> BTreeMap<ParticipantName, Targets> {
        if !self.handoffs.is_empty() {
            return self.handoffs.clone();
        }
        let of = |source: &ParticipantName| {
            let others = names.iter().filter(|name| *name != source);
            others.map(|name| (name.clone(), None)).collect()
        };
        names.iter().map(|name| (name.clone(), of(name))).collect()
    }

    fn executor(
        &self,
        name: &ParticipantName,
        agent: &ChatAgent,
        targets: &Targets,
    ) -> Result<Executor> {
        if targets.is_empty() {
            warn!(agent = %name, "this agent cannot give the conversation to another one, so the workflow may get stuck");
        }
        let memory = Memory::new(Talk::default());
        let tools = self.tools(name, agent, targets, &memory)?;
        let mode = self.autonomous.as_ref();
        let (prompt, max_prompts) = mode.map_or_default(|mode| mode.of(name));
        let start = self.start.as_ref().filter(|start| *start != name);
        let start = start.filter(|_| self.returns_to_start);
        let rules = Rules {
            id: name.as_str().into(),
            answers_go_to: start.map(|start| start.as_str().into()),
            termination: self.termination.clone(),
            prompt,
            max_prompts,
            max_handoffs: self.max_handoffs,
            shared_calls: self.shared_calls,
            handoff_tools: tools.iter().map(|tool| tool.name().to_owned()).collect(),
            memory,
        };
        let mut copy = agent.to_builder().options(&ChatOptions {
            // An agent must not choose two others at once.
            allow_multiple_tool_calls: Some(false),
            ..ChatOptions::default()
        });
        if let Some(text) = self.instructions.as_ref().filter(|_| !tools.is_empty()) {
            copy = copy.instructions(text.as_str());
        }
        rules.executor(Arc::new(copy.tools(tools).build()?))
    }

    fn tools(
        &self,
        name: &ParticipantName,
        agent: &ChatAgent,
        targets: &Targets,
        memory: &Memory<Talk>,
    ) -> Result<Vec<Tool>> {
        let own = agent.options().tools.iter();
        let mut known: HashSet<String> = own.map(|tool| tool.name().to_owned()).collect();
        let mut tools = Vec::with_capacity(targets.len());
        for (target, description) in targets {
            let own = || {
                let mut agents = self.participants.iter();
                let agent = agents.find(|agent| name_of(agent) == *target)?;
                agent.info().description.as_deref().map(str::to_owned)
            };
            let description = description.clone().or_else(own);
            let description = description.filter(|text| !text.is_empty());
            let description =
                description.unwrap_or_else(|| format!("Handoff to the {target} agent."));
            let tool = handoff_tool(target.as_str(), &description, memory);
            if !known.insert(tool.name().to_owned()) {
                let tool = tool.name();
                let text = format!(
                    "Agent '{name}' already has a tool named '{tool}'. Handoff tool name '{tool}' conflicts with existing tool. Please \
                     rename the existing tool or modify the target agent ID to avoid conflicts."
                );
                return Err(invalid(text));
            }
            tools.push(tool);
        }
        Ok(tools)
    }
}

fn name_of(agent: &ChatAgent) -> ParticipantName {
    ParticipantName::from(agent)
}

fn unknown(kind: &str, name: &ParticipantName) -> agent_framework_core::types::Error {
    invalid(format!(
        "{kind} agent '{name}' is not in the participants list"
    ))
}

impl std::fmt::Debug for HandoffBuilder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<_> = self.participants.iter().map(name_of).collect();
        f.debug_struct("HandoffBuilder")
            .field("participants", &names)
            .field("start", &self.start)
            .finish_non_exhaustive()
    }
}
