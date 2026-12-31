//! Values that a server proposes while a person types an argument.

use std::collections::BTreeMap;

use agent_framework_core::types::JsonMap;
use serde_json::{Value, json};

/// What has the argument.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum CompletionTarget {
    /// The prompt with this name on the server.
    Prompt(String),
    /// The resource with this address, or with this template of an address, for example `file:///{path}`.
    Resource(String),
}

/// Asks a server for values that fit what a person typed.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct CompletionRequest {
    /// What has the argument.
    pub target: CompletionTarget,
    /// The name of the argument.
    pub argument: String,
    /// What the person typed so far. It goes to the server.
    pub typed: String,
    /// The other arguments that have a value already. They go to the server too.
    pub known: BTreeMap<String, String>,
}

impl CompletionRequest {
    /// Asks about one argument.
    #[must_use]
    pub fn new(
        target: CompletionTarget,
        argument: impl Into<String>,
        typed: impl Into<String>,
    ) -> Self {
        Self {
            target,
            argument: argument.into(),
            typed: typed.into(),
            known: BTreeMap::new(),
        }
    }

    /// Adds an argument that has a value already.
    #[must_use]
    pub fn with(mut self, argument: impl Into<String>, value: impl Into<String>) -> Self {
        self.known.insert(argument.into(), value.into());
        self
    }

    pub(crate) fn params(&self) -> JsonMap {
        let target = match &self.target {
            CompletionTarget::Prompt(name) => json!({"type": "ref/prompt", "name": name}),
            CompletionTarget::Resource(uri) => json!({"type": "ref/resource", "uri": uri}),
        };
        let argument = json!({"name": self.argument, "value": self.typed});
        let mut params = JsonMap::new();
        params.insert("ref".to_owned(), target);
        params.insert("argument".to_owned(), argument);
        if !self.known.is_empty() {
            params.insert("context".to_owned(), json!({"arguments": self.known}));
        }
        params
    }
}

/// The values of a server, the best one first. They are texts of the server: do not trust them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Completion {
    /// At most 100 values.
    pub values: Vec<String>,
    /// How many values the server has, when it says it.
    pub total: Option<u64>,
    /// The server has more values than these.
    pub has_more: bool,
}

/// The most values of one answer in the protocol.
const MAX_VALUES: usize = 100;

impl Completion {
    pub(crate) fn read(mut result: JsonMap) -> Self {
        let mut fields = match result.remove("completion") {
            Some(Value::Object(fields)) => fields,
            _ => JsonMap::new(),
        };
        let values = match fields.remove("values") {
            Some(Value::Array(values)) => values,
            _ => Vec::new(),
        };
        let is_cut = values.len() > MAX_VALUES;
        let texts = values.into_iter().filter_map(|value| match value {
            Value::String(value) => Some(value),
            _ => None,
        });
        Self {
            values: texts.take(MAX_VALUES).collect(),
            total: fields.get("total").and_then(Value::as_u64),
            has_more: is_cut || fields.get("hasMore").and_then(Value::as_bool) == Some(true),
        }
    }
}
