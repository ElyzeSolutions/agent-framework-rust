//! What a program outside the framework can see of a scenario.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The result of one scenario in one mode.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Outcome {
    /// The turns in order.
    pub turns: Vec<TurnOutcome>,
    /// Places where the program did not follow the script of the model.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<String>,
}

/// The result of one turn.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct TurnOutcome {
    /// The requests to the model. The server fills this in, a runner leaves it empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub requests: Vec<RequestRecord>,
    /// The calls that reached an MCP server: `server` and `call`. The model server fills this in, a runner leaves it empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub mcp: Vec<Value>,
    /// The calls that reached a tool: `tool`, `arguments`, `outcome` and `while_waiting`, in the order of their start.
    ///
    /// `outcome` is `returned`, `failed`, `cancelled` or `running` at the end of the scenario, not at the end of the turn.
    /// So a tool that goes on after the caller left is visible.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<Value>,
    /// The live updates, in the JSON form of the framework.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updates: Option<Vec<Value>>,
    /// The final answer, in the JSON form of the framework.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response: Option<Value>,
    /// The structured output.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub structured: Option<Value>,
    /// The caller stopped before the end.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub stopped: bool,
    /// The error that ended the turn.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<RunError>,
    /// The session after the turn, in the JSON form of the framework.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<Value>,
    /// What the framework gave to `OpenTelemetry` in this turn: `spans`, `metrics` and `events`. Only for a scenario that asks for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub telemetry: Option<Value>,
}

/// A request that reached the model server.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestRecord {
    /// The HTTP method.
    pub method: String,
    /// The path.
    pub path: String,
    /// The chosen headers.
    pub headers: BTreeMap<String, String>,
    /// The whole body.
    pub body: Value,
    /// The client closed the connection while the server still held the answer.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub client_closed: bool,
}

/// An error that a caller gets.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct RunError {
    /// A name that does not depend on the language, for example `model_request_failed`.
    pub kind: String,
    /// The type in the language of the framework. It is not compared.
    #[serde(rename = "type")]
    pub type_name: String,
    /// The text. It is not compared.
    pub text: String,
}
