//! Which options of a request reach the run.
//!
//! The options come from the caller. An agent behind a server has its own model, tools and instructions, so only what tunes the text
//! goes through unless the program says more.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_core::ChatOptions;
use agent_framework_core::types::JsonMap;
use agent_framework_hosting::options::{caller_tool, function_name, set_option};
use agent_framework_hosting::{HostError, HostResult};
use serde_json::Value;

/// The options that go through without a setting, by their names in the framework. They tune only how the text is made.
pub const GENERATION_OPTIONS: [&str; 5] = ["temperature", "top_p", "max_tokens", "stop", "seed"];

/// The options that the documents of OpenAI and the framework know. Only their names go into the log, because a caller can invent others.
/// `model` is not here: each client sends it, and most servers choose the model themselves.
const KNOWN: [&str; 45] = [
    "allow_multiple_tool_calls",
    "audio",
    "background",
    "context_management",
    "conversation_id",
    "frequency_penalty",
    "function_call",
    "functions",
    "include",
    "instructions",
    "logit_bias",
    "logprobs",
    "max_tokens",
    "max_tool_calls",
    "metadata",
    "modalities",
    "n",
    "prediction",
    "presence_penalty",
    "prompt",
    "prompt_cache_key",
    "prompt_cache_retention",
    "reasoning",
    "reasoning_effort",
    "response_format",
    "safety_identifier",
    "seed",
    "service_tier",
    "stop",
    "store",
    "stream_options",
    "temperature",
    "text",
    "tool_choice",
    "tools",
    "top_logprobs",
    "top_p",
    "truncation",
    "user",
    "verbosity",
    "web_search_options",
    "allowed_tools",
    "conversation",
    "extra_body",
    "extra_headers",
];

/// The options of a request that reach the run. The names are the ones of the framework, for example `max_tokens`.
///
/// Without a setting only [`GENERATION_OPTIONS`] go through, and each known option that is left out gives one warning in the log. With
/// [`refuse_others`](Self::refuse_others) the caller gets an error instead.
///
/// The name `function_tools` allows only the functions in `tools`. The caller runs them, and not the server. The name `tools` allows
/// also the tools that the service of the model runs.
///
/// Messages with the role `system` or `developer` are instructions too. They are left out, also with [`all`](Self::all): see
/// [`trust_client_instructions`](Self::trust_client_instructions).
///
/// ```
/// use agent_framework_hosting_openai::AllowedOptions;
///
/// let allowed = AllowedOptions::generation_and(["reasoning"]);
/// assert!(allowed.allows("temperature") && allowed.allows("reasoning"));
/// assert!(!allowed.allows("tools"));
/// ```
#[derive(Debug, Clone, Default)]
pub struct AllowedOptions {
    rule: Rule,
    refuses: bool,
    trusts_instructions: bool,
}

#[derive(Debug, Clone)]
enum Rule {
    /// Holds the options that gave a warning.
    Generation(Arc<Mutex<BTreeSet<&'static str>>>),
    Only(Arc<BTreeSet<String>>),
    All,
}

impl Default for Rule {
    fn default() -> Self {
        Self::Generation(Arc::default())
    }
}

impl From<Rule> for AllowedOptions {
    fn from(rule: Rule) -> Self {
        Self {
            rule,
            refuses: false,
            trusts_instructions: false,
        }
    }
}

/// The functions of the caller, without the tools of the service.
const FUNCTIONS: &str = "function_tools";

/// The fields that the server uses itself. They are no mistake of the caller when they do not reach the run.
const FOR_THE_SERVER: [&str; 5] = [
    "background",
    "conversation_id",
    "metadata",
    "model",
    "store",
];

impl AllowedOptions {
    /// Only these options.
    pub fn only<N: Into<String>>(names: impl IntoIterator<Item = N>) -> Self {
        let names = names.into_iter().map(Into::into).collect();
        Rule::Only(Arc::new(names)).into()
    }

    /// The [`GENERATION_OPTIONS`] and these ones.
    pub fn generation_and<N: Into<String>>(names: impl IntoIterator<Item = N>) -> Self {
        let own = GENERATION_OPTIONS.into_iter().map(str::to_owned);
        Self::only(own.chain(names.into_iter().map(Into::into)))
    }

    /// Each option, also the model, the tools and the instructions. Use it only for callers that you trust as yourself.
    #[must_use]
    pub fn all() -> Self {
        Rule::All.into()
    }

    /// Refuses a request with another option, so the caller learns that the option has no effect.
    #[must_use]
    pub fn refuse_others(mut self) -> Self {
        self.refuses = true;
        self
    }

    /// Keeps the messages of a caller with the role `system` or `developer`. The default is no: a person who writes to your agent must
    /// not give it instructions, so these messages are left out, with a warning in the log. Say yes only when your own program makes the
    /// requests.
    #[must_use]
    pub fn trust_client_instructions(mut self, is_on: bool) -> Self {
        self.trusts_instructions = is_on;
        self
    }

    /// The messages or the items of a request without the ones that the caller cannot send.
    pub(crate) fn messages_in<'a>(&self, body: &'a JsonMap, field: &str) -> Cow<'a, Value> {
        let list = body.get(field).unwrap_or(&Value::Null);
        if self.trusts_instructions {
            Cow::Borrowed(list)
        } else {
            without_instructions(list)
        }
    }

    /// Whether this option reaches the run.
    #[must_use]
    pub fn allows(&self, name: &str) -> bool {
        match &self.rule {
            Rule::Generation(_) => GENERATION_OPTIONS.contains(&name),
            Rule::Only(names) => names.contains(name),
            Rule::All => true,
        }
    }

    /// What of a field reaches the run, for an answer that repeats it.
    pub(crate) fn shown(&self, name: &str, value: &Value) -> Option<Value> {
        if self.allows(name) {
            return Some(value.clone());
        }
        let tools = value
            .as_array()
            .filter(|_| name == "tools" && self.allows(FUNCTIONS))?;
        let functions = tools.iter().filter(|tool| function_name(tool).is_some());
        Some(functions.cloned().collect())
    }

    /// Reads the options of a request. `rename` gives the name of a field in the framework, or `None` for a field that is no option.
    ///
    /// # Errors
    ///
    /// An option has a wrong form, or it is not allowed and [`refuse_others`](Self::refuse_others) is set.
    pub fn read(
        &self,
        body: &JsonMap,
        rename: impl Fn(&str) -> Option<&str>,
    ) -> HostResult<ChatOptions> {
        let mut options = ChatOptions::default();
        let mut dropped = Vec::new();
        for (field, value) in body.iter().filter(|(_, value)| !value.is_null()) {
            let Some(name) = rename(field) else {
                continue;
            };
            let is_own = |tool: &Value| function_name(tool).is_some();
            let has_functions = name == "tools" && self.allows(FUNCTIONS);
            if self.allows(name) {
                set_option(&mut options, name, value).map_err(|text| {
                    HostError::invalid(format!("`{field}` {text}")).with_param(field.clone())
                })?;
                continue;
            }
            if let Some(tools) = value.as_array().filter(|_| has_functions) {
                let functions = tools.iter().filter(|tool| is_own(tool));
                options.tools = functions
                    .filter_map(|json| caller_tool(json).ok())
                    .collect();
                if tools.iter().all(is_own) {
                    continue;
                }
            }
            if self.refuses && !FOR_THE_SERVER.contains(&name) {
                let text = format!("`{field}` is not supported by this server");
                return Err(HostError::invalid(text)
                    .with_code("unsupported_parameter")
                    .with_param(field.clone()));
            }
            dropped.push(name);
        }
        self.report(&dropped);
        Ok(options)
    }

    fn report(&self, dropped: &[&str]) {
        let Rule::Generation(warned) = &self.rule else {
            if !dropped.is_empty() {
                tracing::debug!("dropped {} request option(s)", dropped.len());
            }
            return;
        };
        let mut others = 0;
        for name in dropped {
            let Some(known) = KNOWN.into_iter().find(|known| known == name) else {
                others += 1;
                continue;
            };
            let mut warned = warned.lock().unwrap_or_else(PoisonError::into_inner);
            if warned.insert(known) {
                // Safe in a log: `known` is one of the names in `KNOWN`.
                tracing::warn!(
                    "dropped the request option '{known}'. Set the allowed options to forward it."
                );
            }
        }
        if others > 0 {
            // Safe in a log: `others` is a number.
            tracing::debug!("dropped {others} other request option(s)");
        }
    }
}

/// Leaves out the messages that would give instructions to the model.
pub(crate) fn without_instructions(list: &Value) -> Cow<'_, Value> {
    let is_instruction = |item: &Value| {
        let text = |key: &str| item.get(key).and_then(Value::as_str);
        // The other items of a list have no role.
        matches!(text("role"), Some("system" | "developer"))
            && matches!(text("type"), None | Some("message"))
    };
    let items = list.as_array().map_or(&[][..], Vec::as_slice);
    let count = items.iter().filter(|item| is_instruction(item)).count();
    if count == 0 {
        return Cow::Borrowed(list);
    }
    tracing::warn!(
        count,
        "instructions in the messages of a client were left out; the program can trust them with `trust_client_instructions`"
    );
    let kept = items.iter().filter(|item| !is_instruction(item));
    Cow::Owned(kept.cloned().collect())
}
