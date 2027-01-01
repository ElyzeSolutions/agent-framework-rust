//! The settings of a server.

use std::collections::BTreeSet;
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::Tool;
use agent_framework_core::types::{Content, Error, JsonMap, Result};

use crate::arguments::{ArgumentRules, TraceContext};
use crate::credentials::Credentials;
use crate::elicitation::Elicitation;
use crate::error::wrong_setting;
use crate::sdk::known_version;
use crate::{
    ApprovalRule, McpError, RemoteTool, ResultContent, Sampling, ServerGuard, TaskOptions,
};

/// Makes the contents for the model from a result, as JSON of the protocol.
pub(crate) type ParseResult = Arc<dyn Fn(&JsonMap) -> Result<Vec<Content>> + Send + Sync>;
/// Makes the text for the model from a filled prompt.
pub(crate) type ParsePrompt = Arc<dyn Fn(&JsonMap) -> Result<String> + Send + Sync>;
/// Changes a new tool, for example puts it into a group.
pub(crate) type Adapt = Arc<dyn Fn(&RemoteTool, Tool) -> Tool + Send + Sync>;
/// Gives an error of the program for one of the server.
pub(crate) type Explain = Arc<dyn Fn(&McpError) -> Option<Error> + Send + Sync>;

/// The model loads the tools that it needs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OnDemand {
    pub(crate) always_load: BTreeSet<String>,
}

impl OnDemand {
    /// The model sees no tool of the server at the start, only the three tools that list, load and unload.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The model sees these tools from the start.
    #[must_use]
    pub fn always_load<N: Into<String>>(mut self, names: impl IntoIterator<Item = N>) -> Self {
        self.always_load.extend(names.into_iter().map(Into::into));
        self
    }
}

/// Who can call a tool of a list.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolsFor {
    /// Everybody, each with the own sign-in.
    Everybody,
    /// Only the person who got the list.
    OnePerson,
}

#[derive(Clone)]
pub(crate) struct Settings {
    pub(crate) name: String,
    pub(crate) description: Option<String>,
    pub(crate) load_tools: bool,
    pub(crate) load_prompts: bool,
    pub(crate) prefix: Option<String>,
    pub(crate) allowed: Option<BTreeSet<String>>,
    pub(crate) approval: ApprovalRule,
    pub(crate) request_timeout: Option<Duration>,
    pub(crate) discovery_timeout: Option<Duration>,
    pub(crate) max_pages: Option<usize>,
    pub(crate) max_items: Option<usize>,
    pub(crate) result_content: ResultContent,
    pub(crate) parse_result: Option<ParseResult>,
    pub(crate) parse_prompt: Option<ParsePrompt>,
    pub(crate) max_host_payload_bytes: Option<usize>,
    pub(crate) max_response_bytes: NonZeroUsize,
    pub(crate) max_result_chars: Option<NonZeroUsize>,
    pub(crate) arguments: ArgumentRules,
    pub(crate) sampling: Option<Sampling>,
    pub(crate) elicitation: Option<Elicitation>,
    pub(crate) on_demand: Option<OnDemand>,
    pub(crate) credentials: Option<Arc<dyn Credentials>>,
    pub(crate) headers: http::HeaderMap,
    pub(crate) tasks: Option<TaskOptions>,
    pub(crate) adapt: Option<Adapt>,
    pub(crate) guard: Option<Arc<dyn ServerGuard>>,
    pub(crate) explain: Option<Explain>,
    pub(crate) tools_for: ToolsFor,
    pub(crate) trace_context: Option<TraceContext>,
    pub(crate) shows_text: bool,
    pub(crate) log_level: Option<String>,
    pub(crate) protocol_version: Option<String>,
    pub(crate) max_people: NonZeroUsize,
}

impl Settings {
    pub(crate) fn new(name: String) -> Self {
        Self {
            name,
            description: None,
            load_tools: true,
            load_prompts: true,
            prefix: None,
            allowed: None,
            approval: ApprovalRule::default(),
            request_timeout: Some(Duration::from_secs(30)),
            discovery_timeout: Some(Duration::from_secs(120)),
            max_pages: Some(100),
            max_items: Some(1000),
            result_content: ResultContent::default(),
            parse_result: None,
            parse_prompt: None,
            max_host_payload_bytes: Some(1024 * 1024),
            max_response_bytes: NonZeroUsize::MIN.saturating_add(16 * 1024 * 1024 - 1),
            max_result_chars: None,
            arguments: ArgumentRules::default(),
            sampling: None,
            elicitation: None,
            on_demand: None,
            credentials: None,
            headers: http::HeaderMap::new(),
            tasks: Some(TaskOptions::default()),
            adapt: None,
            guard: None,
            explain: None,
            tools_for: ToolsFor::Everybody,
            trace_context: None,
            shows_text: false,
            log_level: None,
            protocol_version: None,
            max_people: NonZeroUsize::MIN.saturating_add(63),
        }
    }

    pub(crate) fn check(&self) -> Result<()> {
        let is_zero = |limit: Option<usize>| limit == Some(0);
        if self.request_timeout == Some(Duration::ZERO) {
            return Err(wrong_setting("request_timeout must be positive or None."));
        }
        if self.discovery_timeout == Some(Duration::ZERO) {
            return Err(wrong_setting("discovery_timeout must be positive or None."));
        }
        if is_zero(self.max_pages) {
            return Err(wrong_setting(
                "max_discovery_pages must be positive or None.",
            ));
        }
        if is_zero(self.max_items) {
            return Err(wrong_setting(
                "max_discovery_items must be positive or None.",
            ));
        }
        if is_zero(self.max_host_payload_bytes) {
            let text = "max_host_payload_size_bytes must be positive or None.";
            return Err(wrong_setting(text));
        }
        if let Some(version) = &self.protocol_version {
            known_version(version).map_err(|error| wrong_setting(error.to_string()))?;
        }
        if self.on_demand.is_some() && !self.load_tools {
            let text = "use_progressive_disclosure=True requires load_tools=True.";
            return Err(wrong_setting(text));
        }
        self.tasks.as_ref().map_or(Ok(()), TaskOptions::check)
    }

    /// All names of tools that the settings use.
    pub(crate) fn configured_names(&self) -> BTreeSet<&str> {
        let allowed = self.allowed.iter().flatten().map(String::as_str);
        allowed.chain(self.approval.configured_names()).collect()
    }

    pub(crate) fn is_allowed(&self, tool: &RemoteTool) -> bool {
        self.allowed
            .as_ref()
            .is_none_or(|names| tool.names.is_in(names))
    }
}
