//! Which arguments and which `_meta` go to the server.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use agent_framework_core::Values;
use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use serde_json::Value;
use tracing::Span;

use crate::{RemoteKind, RemoteTool};

/// The key of data beside the arguments.
pub(crate) const META: &str = "_meta";

/// Names of the framework. A server that declares one of them does not get the value.
const FRAMEWORK_NAMES: [&str; 9] = [
    "chat_options",
    "tools",
    "tool_choice",
    "session",
    "thread",
    "conversation_id",
    "options",
    "response_format",
    META,
];

/// Names of arguments that go to a tool although its schema does not have them. A value of the program with such a name goes out too.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExtraArguments {
    all: BTreeSet<String>,
    by_tool: BTreeMap<String, BTreeSet<String>>,
}

impl ExtraArguments {
    /// No names.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Names for all tools of the server.
    #[must_use]
    pub fn for_all<N: Into<String>>(mut self, names: impl IntoIterator<Item = N>) -> Self {
        self.all.extend(names.into_iter().map(Into::into));
        self
    }

    /// Names for one tool. It is the name that the server uses.
    #[must_use]
    pub fn for_tool<N: Into<String>>(
        mut self,
        tool: impl Into<String>,
        names: impl IntoIterator<Item = N>,
    ) -> Self {
        let known = self.by_tool.entry(tool.into()).or_default();
        known.extend(names.into_iter().map(Into::into));
        self
    }

    fn contains(&self, tool: &str, argument: &str) -> bool {
        self.all.contains(argument)
            || self
                .by_tool
                .get(tool)
                .is_some_and(|names| names.contains(argument))
    }
}

/// Which arguments go to a tool.
#[derive(Clone, Default)]
pub(crate) struct ArgumentRules {
    pub(crate) extra: ExtraArguments,
    /// Values of the program that fill what the model did not give.
    pub(crate) forwarded: BTreeSet<String>,
    /// Values that only the program gives.
    pub(crate) forced: BTreeSet<String>,
    /// The forced values that are the same for each call.
    pub(crate) fixed: JsonMap,
}

impl ArgumentRules {
    /// The arguments for a tool.
    ///
    /// A server writes its schema itself. So a value of the program goes out only when the program names it, in `forwarded` or `forced`
    /// for tools that declare it, or in `extra`. `tool` is `None` for a tool that is not in the list. Then only the extra names go out.
    pub(crate) fn for_tool(
        &self,
        name: &str,
        tool: Option<&RemoteTool>,
        values: &Values,
        arguments: JsonMap,
    ) -> Result<JsonMap> {
        let is_declared = |argument: &str| tool.is_some_and(|tool| tool.declares(argument));
        let is_extra = |argument: &str| argument != META && self.extra.contains(name, argument);
        let is_forwarded = |argument: &str| {
            argument != META && self.forwarded.contains(argument) && is_declared(argument)
        };
        let is_allowed = |argument: &str| {
            !self.forced.contains(argument)
                && (is_extra(argument)
                    || !FRAMEWORK_NAMES.contains(&argument) && is_declared(argument))
        };
        let mut result = JsonMap::new();
        for (argument, value) in values.all_json() {
            if is_extra(argument) || is_forwarded(argument) {
                result.insert(argument.clone(), value.clone());
            }
        }
        let given = arguments.into_iter();
        result.extend(given.filter(|(argument, _)| is_allowed(argument)));
        for argument in self.forced_names() {
            if is_declared(argument) || is_extra(argument) {
                let value = self.forced_value(name, argument, values)?;
                result.insert(argument.to_owned(), value.clone());
            }
        }
        Ok(result)
    }

    /// The names of the values that only the program gives to a tool. Never the one of the field for the protocol itself.
    pub(crate) fn forced_names(&self) -> impl Iterator<Item = &str> {
        let names = self.forced.iter().map(String::as_str);
        names.filter(|name| *name != META)
    }

    /// The names of the arguments that only the program gives to this tool or prompt.
    pub(crate) fn forced_for(&self, remote: &RemoteTool) -> BTreeSet<String> {
        let name = remote.remote_name();
        let is_extra = |argument: &str| {
            remote.kind() == RemoteKind::Tool && self.extra.contains(name, argument)
        };
        let forced = self
            .forced
            .iter()
            .filter(|argument| remote.declares(argument) || is_extra(argument));
        let is_meta = |argument: &str| remote.kind() == RemoteKind::Tool && argument == META;
        forced
            .filter(|argument| !is_meta(argument))
            .cloned()
            .collect()
    }

    /// The arguments for a prompt. All go out, and only the program gives the forced ones. The protocol has only texts here.
    pub(crate) fn for_prompt(
        &self,
        name: &str,
        prompt: Option<&RemoteTool>,
        values: &Values,
        mut arguments: JsonMap,
    ) -> Result<JsonMap> {
        for argument in &self.forced {
            let is_declared = prompt.is_some_and(|prompt| prompt.declares(argument));
            if is_declared || arguments.contains_key(argument) {
                let value = match self.forced_value(name, argument, values)? {
                    Value::String(text) => text.clone(),
                    other => other.to_string(),
                };
                arguments.insert(argument.clone(), value.into());
            }
        }
        Ok(arguments)
    }

    /// Without a value nothing is sent: the one of the model must not count, and the server could take a missing one as "all".
    fn forced_value<'a>(
        &'a self,
        name: &str,
        argument: &str,
        values: &'a Values,
    ) -> Result<&'a Value> {
        let value = self.fixed.get(argument).or_else(|| values.json(argument));
        value.filter(|value| !value.is_null()).ok_or_else(|| {
            wrong(format!(
                "'{name}' of the MCP server needs the argument '{argument}' from the program, and this run has no value for it."
            ))
        })
    }
}

/// Gives the trace context of now as keys and texts, for example `traceparent`. Without it, the place of the span of the call goes out.
pub(crate) type TraceContext = Arc<dyn Fn() -> Vec<(String, String)> + Send + Sync>;

/// The `_meta` of a call. The later part wins: values of the program, trace context, `_meta` of the tool from its list. Some servers
/// want the last one back.
pub(crate) fn meta(
    values: &Values,
    trace: Option<&TraceContext>,
    span: &Span,
    tool: Option<&RemoteTool>,
) -> Result<Option<JsonMap>> {
    let mut meta = match values.json(META) {
        None | Some(Value::Null) => JsonMap::new(),
        Some(Value::Object(meta)) => meta.clone(),
        Some(_) => {
            return Err(wrong(
                "MCP tool metadata provided via _meta must be a JSON object.",
            ));
        }
    };
    if let Some(trace) = trace {
        let entries = trace().into_iter();
        meta.extend(entries.map(|(key, value)| (key, Value::String(value))));
    } else if let Some(place) = Telemetry::of(values).sink().trace_context(span) {
        meta.insert("traceparent".to_owned(), Value::String(place.traceparent));
    }
    if let Some(of_tool) = tool.and_then(RemoteTool::meta) {
        meta.extend(
            of_tool
                .iter()
                .map(|(key, value)| (key.clone(), value.clone())),
        );
    }
    if let Some(key) = meta.keys().find(|key| !is_meta_key(key)) {
        return Err(wrong(format!("Invalid MCP _meta key name: '{key}'.")));
    }
    Ok((!meta.is_empty()).then_some(meta))
}

fn wrong(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::ToolExecution, text)
}

/// The form of the protocol: an optional prefix of labels with a slash, and a name.
fn is_meta_key(key: &str) -> bool {
    let (prefix, name) = match key.split_once('/') {
        Some((prefix, name)) => (Some(prefix), name),
        None => (None, key),
    };
    let is_label = |label: &str| {
        label.starts_with(|c: char| c.is_ascii_alphabetic())
            && label.ends_with(|c: char| c.is_ascii_alphanumeric())
            && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    };
    let is_name = name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.ends_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
    is_name && prefix.is_none_or(|prefix| prefix.split('.').all(is_label))
}
