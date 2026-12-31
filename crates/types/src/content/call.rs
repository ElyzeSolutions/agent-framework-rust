use std::fmt;

use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;

use super::{Content, ContentKind};
use crate::JsonMap;

/// The only text about an error of a tool that goes into JSON. The real one can hold data that must stay in the process.
pub(super) const HIDDEN_ERROR: &str = "FunctionInvocationError";

/// The arguments of a call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Arguments {
    /// JSON as text. In a stream it can be a part of the JSON.
    Text(String),
    /// A JSON object.
    Map(JsonMap),
}

impl Arguments {
    /// True without any argument: an empty text or an empty object.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Text(text) => text.is_empty(),
            Self::Map(map) => map.is_empty(),
        }
    }

    /// The arguments as an object. A text that is not a JSON object comes back as `{"raw": ...}`.
    #[must_use]
    pub fn to_map(&self) -> JsonMap {
        let raw = |value: Value| JsonMap::from_iter([("raw".to_owned(), value)]);
        match self {
            Self::Map(map) => map.clone(),
            Self::Text(text) if text.is_empty() => JsonMap::new(),
            Self::Text(text) => match serde_json::from_str(text) {
                Ok(Value::Object(map)) => map,
                Ok(other) => raw(other),
                Err(_) => raw(Value::from(text.as_str())),
            },
        }
    }
}

impl From<&str> for Arguments {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl From<String> for Arguments {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

impl From<JsonMap> for Arguments {
    fn from(map: JsonMap) -> Self {
        Self::Map(map)
    }
}

/// The model calls a function.
#[derive(Clone, Default, PartialEq, Serialize)]
pub struct FunctionCall {
    /// The id of the provider that links the call with its result. It can be empty, and a later call can use it again.
    pub call_id: String,
    /// The name of the function.
    pub name: String,
    /// The arguments.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arguments: Option<Arguments>,
    /// Why the call cannot run. JSON and `Debug` have a fixed text in its place.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "hidden")]
    pub exception: Option<String>,
    /// The call tells what happened. Nobody must run it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub informational_only: bool,
    /// The name of the server that has the function.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_name: Option<String>,
    /// The state of the item at the provider.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// The provider runs the call. The framework must never run it.
    pub hosted: bool,
    /// The id of the framework for this one call. It is unique, also when the provider uses a `call_id` again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

impl FunctionCall {
    /// A call of a local function, without an id of the framework.
    pub fn new(
        call_id: impl Into<String>,
        name: impl Into<String>,
        arguments: impl Into<Arguments>,
    ) -> Self {
        Self {
            call_id: call_id.into(),
            name: name.into(),
            arguments: Some(arguments.into()),
            ..Self::default()
        }
    }

    /// The arguments as an object; empty when there are none.
    #[must_use]
    pub fn arguments_map(&self) -> JsonMap {
        self.arguments.as_ref().map_or_default(Arguments::to_map)
    }
}

impl fmt::Debug for FunctionCall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Without `..`, so that nobody forgets a new field.
        let Self {
            call_id,
            name,
            arguments,
            exception,
            informational_only,
            server_name,
            status,
            hosted,
            id,
        } = self;
        f.debug_struct("FunctionCall")
            .field("call_id", call_id)
            .field("name", name)
            .field("arguments", arguments)
            .field("exception", &exception.as_ref().map(|_| HIDDEN_ERROR))
            .field("informational_only", informational_only)
            .field("server_name", server_name)
            .field("status", status)
            .field("hosted", hosted)
            .field("id", id)
            .finish()
    }
}

/// The answer to a call.
#[derive(Clone, Default, PartialEq, Serialize)]
pub struct FunctionResult {
    /// The id of the provider for the call.
    pub call_id: String,
    /// The real error when the function failed. JSON and `Debug` have a fixed text in its place.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "hidden")]
    pub exception: Option<String>,
    /// The texts of the items, one per line. Data from another program can hold any JSON here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    /// The parts of the result.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<Content>>,
    /// The state of the item at the provider.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// The id of the framework for the call that this result answers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

impl fmt::Debug for FunctionResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            call_id,
            exception,
            result,
            items,
            status,
            id,
        } = self;
        f.debug_struct("FunctionResult")
            .field("call_id", call_id)
            .field("exception", &exception.as_ref().map(|_| HIDDEN_ERROR))
            .field("result", result)
            .field("items", items)
            .field("status", status)
            .field("id", id)
            .finish()
    }
}

impl FunctionResult {
    /// A result with these parts. Its text is the text of all parts that are not empty, one per line.
    pub fn new(call_id: impl Into<String>, items: Vec<Content>) -> Self {
        let texts: Vec<_> = items
            .iter()
            .filter_map(Content::as_text)
            .filter(|text| !text.is_empty())
            .collect();
        Self {
            call_id: call_id.into(),
            result: Some(Value::from(texts.join("\n"))),
            items: Some(items),
            ..Self::default()
        }
    }

    /// The text of the result; empty when it has none.
    #[must_use]
    pub fn text(&self) -> &str {
        self.result
            .as_ref()
            .and_then(Value::as_str)
            .unwrap_or_default()
    }
}

/// A call that waits for the decision of a person.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct ApprovalRequest {
    /// For a local call the framework id of the call, for a hosted call the id of the provider.
    pub id: String,
    /// The exact call: a function call, or a call of an MCP server.
    pub function_call: Box<Content>,
}

impl ApprovalRequest {
    /// A question about this call. The id comes back with the answer.
    #[must_use]
    pub fn new(id: impl Into<String>, function_call: Content) -> Self {
        Self {
            id: id.into(),
            function_call: Box::new(function_call),
        }
    }

    /// The name of the tool that wants to run.
    #[must_use]
    pub fn tool_name(&self) -> &str {
        match &self.function_call.kind {
            ContentKind::FunctionCall(call) => &call.name,
            ContentKind::McpCall(call) => &call.tool_name,
            // No other content is a call.
            _ => "",
        }
    }

    /// The name of the server that has the tool, when the call has it.
    #[must_use]
    pub fn server_name(&self) -> Option<&str> {
        match &self.function_call.kind {
            ContentKind::FunctionCall(call) => call.server_name.as_deref(),
            ContentKind::McpCall(call) => call.server_name.as_deref(),
            _ => None,
        }
    }

    /// The arguments that the tool gets; empty when there are none.
    #[must_use]
    pub fn arguments(&self) -> JsonMap {
        let arguments = match &self.function_call.kind {
            ContentKind::FunctionCall(call) => call.arguments.as_ref(),
            ContentKind::McpCall(call) => call.arguments.as_ref(),
            _ => None,
        };
        arguments.map_or_default(Arguments::to_map)
    }
}

/// The decision of a person.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct ApprovalResponse {
    /// The id of the request.
    pub id: String,
    /// Yes or no. Only a real `true` in JSON is a yes.
    pub approved: bool,
    /// The call of the request. It can be absent: the recorded call counts, never this one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub function_call: Option<Box<Content>>,
}

impl ApprovalResponse {
    /// The answer to the question with this id.
    #[must_use]
    pub fn new(id: impl Into<String>, approved: bool) -> Self {
        Self {
            id: id.into(),
            approved,
            function_call: None,
        }
    }
}

#[expect(
    clippy::ref_option,
    reason = "serde calls this function with a reference to the field"
)]
fn hidden<S: Serializer>(_: &Option<String>, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(HIDDEN_ERROR)
}
