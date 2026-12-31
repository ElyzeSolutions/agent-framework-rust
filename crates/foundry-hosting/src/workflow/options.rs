//! The options of a turn for the agents of a workflow. The host keeps the messages in its checkpoints, so nobody else may.

use std::collections::BTreeMap;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{Agent, ChatOptions, Instructions, ToolChoice};
use agent_framework_workflows::{Workflow, WorkflowRun};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::conflict::WorkflowConflict;
use super::turn::WorkflowTurn;
use crate::InvalidHostedRequest;
use crate::config::wrong;

/// Fields of a request to a model that decide where a conversation goes on or who asks. Only the host sets them.
const CONTROLS: [&str; 20] = [
    "additional_function_arguments",
    "background",
    "call_id",
    "checkpoint_id",
    "checkpoint_storage",
    "continuation_token",
    "conversation",
    "conversation_id",
    "input",
    "messages",
    "previous_response_id",
    "response_id",
    "responses",
    "service_session_id",
    "session",
    "session_id",
    "agent_session_id",
    "store",
    "stream",
    "user_id",
];

/// The place of the options in the metadata of a checkpoint.
const SAVED: &str = "foundry_hosting_options";

fn has_control(options: &ChatOptions) -> bool {
    let is_set = |name: &&str| options.extra.get(*name).is_some_and(|one| !one.is_null());
    options.conversation_id.is_some()
        || options.continuation_token.is_some()
        || CONTROLS.iter().any(is_set)
}

/// The options of one turn.
#[derive(Clone, Default)]
pub(super) struct TurnOptions {
    all: ChatOptions,
    executors: BTreeMap<String, ChatOptions>,
}

impl TurnOptions {
    /// Takes the options of a turn. It refuses the ones that belong to the host.
    pub(super) fn of(turn: &WorkflowTurn) -> Result<Self> {
        let mut each = turn.executor_options.values().chain([&turn.options]);
        if each.any(|options| options.store.is_some() || has_control(options)) {
            let text =
                "Workflow model options cannot override hosting, agent, or transport controls.";
            return Err(InvalidHostedRequest::turn(text).into());
        }
        Ok(Self {
            all: turn.options.clone(),
            executors: turn.executor_options.clone(),
        })
    }

    /// Gives the options to a run. An agent whose model service would keep the messages gets `store: false`. Other services may not
    /// know this option, so they do not get it.
    pub(super) fn give_to(&self, run: WorkflowRun) -> WorkflowRun {
        let own = self.clone();
        run.options(move |executor_id, agent| own.choose(executor_id, agent))
    }

    fn choose(&self, executor_id: &str, agent: &dyn Agent) -> ChatOptions {
        let mut options = match self.executors.get(executor_id) {
            Some(own) => self.all.merge(own),
            None => self.all.clone(),
        };
        if agent
            .setup()
            .is_none_or(|setup| setup.service_keeps(&options))
        {
            options.store = Some(false);
        }
        options
    }

    /// The options in the metadata of a checkpoint. Another process needs them to go on with the turn.
    pub(super) fn save(&self) -> Result<JsonMap> {
        let saved = SavedTurn {
            all: Saved::of(&self.all),
            executors: self
                .executors
                .iter()
                .map(|(id, options)| (id.clone(), Saved::of(options)))
                .collect(),
        };
        if saved == SavedTurn::default() {
            return Ok(JsonMap::new());
        }
        let saved = serde_json::to_value(saved)?;
        Ok(JsonMap::from_iter([(SAVED.to_owned(), saved)]))
    }

    /// Reads the options of a turn that did not finish.
    pub(super) fn restore(metadata: &JsonMap) -> Result<Self> {
        let Some(saved) = metadata.get(SAVED) else {
            return Ok(Self::default());
        };
        let saved: SavedTurn = serde_json::from_value(saved.clone()).map_err(|_| {
            Error::new(
                ErrorKind::WorkflowCheckpoint,
                "Invalid persisted workflow options.",
            )
        })?;
        let executors = saved.executors.into_iter();
        let executors = executors.map(|(id, options)| Ok((id, options.read()?)));
        Ok(Self {
            all: saved.all.read()?,
            executors: executors.collect::<Result<_>>()?,
        })
    }
}

#[derive(Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct SavedTurn {
    all: Saved,
    executors: BTreeMap<String, Saved>,
}

/// The options that are plain values.
#[derive(Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    model: Option<String>,
    instructions: Option<String>,
    tool_choice: Option<Value>,
    allow_multiple_tool_calls: Option<bool>,
    temperature: Option<f64>,
    top_p: Option<f64>,
    max_tokens: Option<u32>,
    stop: Option<Vec<String>>,
    seed: Option<i64>,
    logit_bias: BTreeMap<String, f64>,
    frequency_penalty: Option<f64>,
    presence_penalty: Option<f64>,
    metadata: JsonMap,
    user: Option<String>,
    /// There was more: tools, a form for the answer, or fields of one service, which can be secret. Nobody can go on without them.
    is_partial: bool,
}

impl Saved {
    fn of(options: &ChatOptions) -> Self {
        let options = options.clone();
        let is_partial = !options.tools.is_empty()
            || options.response_format.is_some()
            || !options.extra.is_empty()
            || !options.additional_properties.is_empty();
        let (instructions, has_parts) = match options.instructions {
            Some(Instructions::Text(text)) => (Some(text), false),
            other => (None, other.is_some()),
        };
        Self {
            model: options.model,
            instructions,
            tool_choice: options.tool_choice.as_ref().map(ToolChoice::to_json),
            allow_multiple_tool_calls: options.allow_multiple_tool_calls,
            temperature: options.temperature,
            top_p: options.top_p,
            max_tokens: options.max_tokens,
            stop: options.stop,
            seed: options.seed,
            logit_bias: options.logit_bias,
            frequency_penalty: options.frequency_penalty,
            presence_penalty: options.presence_penalty,
            metadata: options.metadata,
            user: options.user,
            is_partial: is_partial || has_parts,
        }
    }

    fn read(self) -> Result<ChatOptions> {
        if self.is_partial {
            return Err(WorkflowConflict::blocked().into());
        }
        let choice = self.tool_choice.as_ref().map(ToolChoice::from_json);
        Ok(ChatOptions {
            model: self.model,
            instructions: self.instructions.map(Instructions::Text),
            tool_choice: choice.transpose()?.flatten(),
            allow_multiple_tool_calls: self.allow_multiple_tool_calls,
            temperature: self.temperature,
            top_p: self.top_p,
            max_tokens: self.max_tokens,
            stop: self.stop,
            seed: self.seed,
            logit_bias: self.logit_bias,
            frequency_penalty: self.frequency_penalty,
            presence_penalty: self.presence_penalty,
            metadata: self.metadata,
            user: self.user,
            ..ChatOptions::default()
        })
    }
}

/// Checks that only the host keeps the messages of the agents.
pub(super) fn check_agents(workflow: &Workflow, is_stored: bool) -> Result<()> {
    for executor in workflow.graph().executors() {
        if let Some(inner) = executor.workflow() {
            check_agents(inner, is_stored)?;
        }
        let Some(agent) = executor.agent() else {
            continue;
        };
        let setup = agent.setup().ok_or_else(|| {
            wrong(format!(
                "The agent of the executor '{}' does not say who keeps its messages. Use ChatAgent, or give your agent a `setup`.",
                executor.id()
            ))
        })?;
        if has_control(&setup.options) {
            return Err(wrong(
                "Native workflow agents cannot have downstream continuation or hosting identity defaults.",
            ));
        }
        if !is_stored && setup.saves_outside() {
            let text = "store=false cannot disable an external workflow HistoryProvider.";
            return Err(InvalidHostedRequest::turn(text).into());
        }
    }
    Ok(())
}
