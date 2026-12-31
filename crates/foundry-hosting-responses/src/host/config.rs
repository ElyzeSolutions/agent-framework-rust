//! Who keeps what, and whether the agent fits to it.

use agent_framework_core::types::{Error, ErrorKind, JsonMap};
use agent_framework_core::{Agent, AgentSetup, ChatOptions, keys};
use serde_json::Value;

/// Who keeps the conversation of a stored answer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum HistorySource {
    /// The host. The model gets the stored items with each request, and its service keeps nothing.
    #[default]
    Host,
    /// The agent, with its own histories or its own service.
    Agent,
    /// The service of the model. The host saves only the name of the conversation there.
    InferenceService,
}

/// Who works on an answer with `background: true`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum BackgroundSource {
    /// This process.
    #[default]
    Host,
    /// The service of the model. The host asks it again and again until the answer is there.
    InferenceService,
}

/// Options that would name a user or a session of the service.
const IDENTITY: [&str; 5] = [
    "session_id",
    "agent_session_id",
    "user_id",
    "call_id",
    "service_session_id",
];
/// Options that would go on with a conversation at the service of the model.
const CONTINUATION: [&str; 5] = [
    "conversation_id",
    "previous_response_id",
    "conversation",
    "continuation_token",
    "response_id",
];

pub(super) fn wrong(text: &str) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}

/// True when the options ask the service of the model for work in the background.
pub(super) fn is_background(options: &ChatOptions) -> bool {
    options.extra.get("background") == Some(&Value::Bool(true))
}

fn named(options: &ChatOptions, names: &[&'static str]) -> Vec<&'static str> {
    let is_there = |map: &JsonMap, name: &str| map.get(name).is_some_and(|it| !it.is_null());
    let is_set = |name: &&&str| match **name {
        "conversation_id" => options.conversation_id.is_some(),
        "continuation_token" => options.continuation_token.is_some(),
        name => is_there(&options.extra, name) || is_there(&options.additional_properties, name),
    };
    names.iter().filter(is_set).copied().collect()
}

/// What the host knows about one agent.
#[derive(Debug, Clone, Default)]
pub(super) struct Configuration {
    /// The host gives the conversation to the model.
    pub(super) host_history: bool,
    /// The service of the model keeps answers when nobody says no.
    pub(super) service_stores: bool,
    /// `None`: nobody can say who keeps the messages of this agent.
    pub(super) setup: Option<AgentSetup>,
}

impl Configuration {
    /// Checks the agent. The error is a text for the caller, because a function can make another agent for each request.
    pub(super) fn of(
        agent: &dyn Agent,
        history: HistorySource,
        background: BackgroundSource,
    ) -> Result<Self, String> {
        let setup = agent.setup();
        let options = setup.as_ref().map(|setup| &setup.options);
        let stores = setup.as_ref().is_some_and(|setup| setup.service_stores);
        if background == BackgroundSource::InferenceService && !stores {
            return Err("Provider background requires a RawAgent with a storing, resumable Responses client.".to_owned());
        }
        if background == BackgroundSource::Host && options.is_some_and(is_background) {
            return Err("background_source='host_managed' runs background work in the Responses host and does not support provider background; remove `background=True` from the agent's default_options.".to_owned());
        }
        let identity = options.map_or_default(|options| named(options, &IDENTITY));
        if !identity.is_empty() {
            let names = identity.join(", ");
            return Err(format!(
                "Model defaults cannot supply Foundry platform identity: {names}."
            ));
        }
        if history == HistorySource::Agent {
            return Ok(Self {
                host_history: false,
                service_stores: stores,
                setup,
            });
        }
        let Some(setup) = setup else {
            return Err("history_source='host_managed' and 'inference_service' require a RawAgent so hosting can enforce downstream storage. Use history_source='agent_managed' for a custom SupportsAgentRun implementation on stored requests.".to_owned());
        };
        check_history(&setup, history)?;
        Ok(Self {
            host_history: history == HistorySource::Host,
            service_stores: stores,
            setup: Some(setup),
        })
    }

    /// The options of the agent that would go on with a conversation at the service of the model.
    pub(super) fn continuations(&self) -> Vec<&'static str> {
        let options = self.setup.as_ref().map(|setup| &setup.options);
        options.map_or_default(|options| named(options, &CONTINUATION))
    }
}

fn check_history(setup: &AgentSetup, history: HistorySource) -> Result<(), String> {
    if history == HistorySource::InferenceService && !setup.service_stores {
        return Err("history_source='inference_service' requires a storing client that declares STORES_BY_DEFAULT=True.".to_owned());
    }
    let names = named(&setup.options, &CONTINUATION);
    if !names.is_empty() {
        let names = names.join(", ");
        return Err(format!(
            "history_source='host_managed' or 'inference_service' cannot use developer defaults for downstream continuation: {names}. \
             Use history_source='agent_managed' to retain developer-controlled continuation."
        ));
    }
    // Each agent has the usual history in its session. The host takes it out of the session, so it never doubles a message.
    let is_usual = |id: &str, in_session: bool| in_session && id == keys::HISTORY;
    let mut histories = setup.histories.iter();
    if histories.any(|it| it.loads && !is_usual(&it.id, it.in_session)) {
        return Err("The selected history_source conflicts with a load-enabled HistoryProvider. Remove that provider or select history_source='agent_managed'.".to_owned());
    }
    let is_host = history == HistorySource::Host;
    if is_host && !setup.service_stores && setup.options.store == Some(true) {
        return Err("The chat client does not store by default, but the agent sets a downstream store option. Remove that developer-owned default rather than letting hosting change it.".to_owned());
    }
    Ok(())
}
