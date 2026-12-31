//! Which options of a request reach the run.
//!
//! The options come from the caller. An agent behind a server has its own model, tools and instructions, so only what tunes the text
//! goes through unless the program says more.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_core::types::JsonMap;
use agent_framework_core::{
    ChatOptions, JsonSchemaFormat, ResponseFormat, Tool, ToolChoice, ToolMode,
};
use agent_framework_hosting::{HostError, HostResult};
use serde_json::{Value, json};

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
        let functions = tools.iter().filter(|tool| tool_name(tool).is_some());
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
            let is_own = |tool: &Value| tool_name(tool).is_some();
            let has_functions = name == "tools" && self.allows(FUNCTIONS);
            if self.allows(name) {
                set(&mut options, name, value).map_err(|text| {
                    HostError::invalid(format!("`{field}` {text}")).with_param(field.clone())
                })?;
                continue;
            }
            if let Some(tools) = value.as_array().filter(|_| has_functions) {
                let functions = tools.iter().filter(|tool| is_own(tool));
                options.tools = functions.filter_map(|json| tool(json).ok()).collect();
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
                tracing::warn!(
                    "dropped the request option '{known}'. Set the allowed options to forward it."
                );
            }
        }
        if others > 0 {
            tracing::debug!("dropped {others} other request option(s)");
        }
    }
}

type Read<T> = Result<T, &'static str>;

/// Puts one option in its place. An option that the framework has no field for goes to the model as it is.
fn set(options: &mut ChatOptions, name: &str, value: &Value) -> Read<()> {
    match name {
        "model" => options.model = Some(text(value)?),
        "instructions" => options.instructions = Some(text(value)?.into()),
        "user" => options.user = Some(text(value)?),
        "store" => options.store = Some(flag(value)?),
        "allow_multiple_tool_calls" => options.allow_multiple_tool_calls = Some(flag(value)?),
        "temperature" => options.temperature = Some(number(value)?),
        "top_p" => options.top_p = Some(number(value)?),
        "frequency_penalty" => options.frequency_penalty = Some(number(value)?),
        "presence_penalty" => options.presence_penalty = Some(number(value)?),
        "seed" => options.seed = Some(value.as_i64().ok_or("must be a whole number")?),
        "max_tokens" => {
            let count = value.as_u64().and_then(|count| u32::try_from(count).ok());
            let count = count.filter(|count| *count > 0);
            options.max_tokens = Some(count.ok_or("must be a positive whole number")?);
        }
        "stop" => options.stop = Some(stops(value)?),
        "metadata" => options.metadata.clone_from(map(value)?),
        "logit_bias" => {
            let pairs = map(value)?.iter();
            let pairs = pairs.map(|(token, bias)| Ok((token.clone(), number(bias)?)));
            options.logit_bias = pairs.collect::<Read<BTreeMap<_, _>>>()?;
        }
        "tools" => {
            let tools = value.as_array().ok_or("must be a list")?;
            options.tools = tools.iter().map(tool).collect::<Read<_>>()?;
        }
        "tool_choice" => match tool_choice(value) {
            Some(choice) => options.tool_choice = Some(choice),
            None => keep(options, name, value),
        },
        "response_format" => match response_format(value) {
            Some(format) => options.response_format = Some(format),
            None => return Err("has a form that is not known"),
        },
        _ => keep(options, name, value),
    }
    Ok(())
}

fn keep(options: &mut ChatOptions, name: &str, value: &Value) {
    options.extra.insert(name.to_owned(), value.clone());
}

fn text(value: &Value) -> Read<String> {
    value.as_str().map(str::to_owned).ok_or("must be a string")
}

fn flag(value: &Value) -> Read<bool> {
    value.as_bool().ok_or("must be true or false")
}

fn number(value: &Value) -> Read<f64> {
    value.as_f64().ok_or("must be a number")
}

fn map(value: &Value) -> Read<&JsonMap> {
    value.as_object().ok_or("must be an object")
}

fn stops(value: &Value) -> Read<Vec<String>> {
    const WRONG: &str = "must be a string or a list of strings";
    if let Some(stop) = value.as_str() {
        return Ok(vec![stop.to_owned()]);
    }
    let stops = value.as_array().ok_or(WRONG)?.iter();
    stops
        .map(|stop| stop.as_str().map(str::to_owned).ok_or(WRONG))
        .collect()
}

/// The name of a function. `None`: this is no function.
fn tool_name(json: &Value) -> Option<&str> {
    json.get("type").filter(|kind| *kind == "function")?;
    let name = json.get("function").unwrap_or(json).get("name")?.as_str();
    name.filter(|name| !name.is_empty())
}

/// A tool of the caller. A function becomes a declaration: the caller runs it, never the server. Other tools go to the model as they are.
fn tool(json: &Value) -> Read<Tool> {
    let fields = json.as_object().ok_or("must be a list of objects")?;
    // Chat Completions puts the function one level deeper.
    let function = fields.get("function").and_then(Value::as_object);
    let function = function.unwrap_or(fields);
    let Some(name) = tool_name(json) else {
        return Ok(Tool::service(fields.clone()));
    };
    let description = function.get("description").and_then(Value::as_str);
    let schema = function
        .get("parameters")
        .filter(|schema| schema.is_object());
    let schema = schema
        .cloned()
        .unwrap_or_else(|| json!({"type": "object", "properties": {}}));
    let tool = Tool::declaration(name, description.unwrap_or_default(), schema);
    let strict = function.get("strict").and_then(Value::as_bool);
    Ok(match strict {
        Some(strict) => tool.with_property("strict", strict),
        None => tool,
    })
}

/// `None` for a choice that the framework has no word for.
fn tool_choice(value: &Value) -> Option<ToolChoice> {
    let mode = |name: Option<&str>| match name? {
        "auto" => Some(ToolChoice::AUTO),
        "none" => Some(ToolChoice::NONE),
        "required" => Some(ToolChoice::REQUIRED),
        _ => None,
    };
    let Some(fields) = value.as_object() else {
        return mode(value.as_str());
    };
    let text = |key: &str| fields.get(key).and_then(Value::as_str);
    match text("type")? {
        "function" | "custom" => {
            let inner = fields.get("function").or_else(|| fields.get("custom"));
            let inner = inner.and_then(|inner| inner.get("name")?.as_str());
            let name = text("name").or(inner).filter(|name| !name.is_empty())?;
            Some(ToolChoice::function(name))
        }
        "allowed_tools" => {
            let list = fields.get("allowed_tools").unwrap_or(value);
            let choice = mode(list.get("mode").and_then(Value::as_str))?;
            let names = list.get("tools")?.as_array()?.iter().filter_map(|tool| {
                let inner = tool.get("function").unwrap_or(tool);
                inner.get("name")?.as_str()
            });
            (choice.mode != ToolMode::None).then(|| choice.only(names))
        }
        _ => None,
    }
}

fn response_format(value: &Value) -> Option<ResponseFormat> {
    Some(match value.get("type")?.as_str()? {
        "text" => ResponseFormat::Text,
        "json_object" => ResponseFormat::JsonObject,
        "json_schema" => {
            let format = value.get("json_schema").unwrap_or(value);
            let text = |key: &str| format.get(key).and_then(Value::as_str).map(str::to_owned);
            ResponseFormat::JsonSchema(JsonSchemaFormat {
                name: text("name")?,
                schema: Arc::new(format.get("schema")?.clone()),
                strict: format
                    .get("strict")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                description: text("description"),
            })
        }
        _ => return None,
    })
}
