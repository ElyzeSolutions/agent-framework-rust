//! An agent or a workflow as a tool of the MCP server of the app.

use std::fmt;

use agent_framework_core::types::{Error, ErrorKind, Result};
use http::{HeaderMap, HeaderName, HeaderValue};
use serde_json::{Value, json};

use crate::request::check_session;

const QUERY: &str = "query";
const INPUT: &str = "input";
const SESSION: &str = "sessionId";
/// The name of older callers. The tool does not show it.
const OLD_SESSION: &str = "threadId";

const NO_CONTEXT: &str = "Invalid MCP context format.";

/// The arguments of the tool of an agent, as the host wants them.
pub(crate) fn agent_properties() -> Value {
    json!([
        {
            "propertyName": QUERY, "propertyType": "string",
            "description": "The query to send to the agent.", "isRequired": true, "isArray": false,
        },
        {
            "propertyName": SESSION, "propertyType": "string",
            "description": "Optional session identifier for conversation continuity.",
            "isRequired": false, "isArray": false,
        },
    ])
}

/// The argument of the tool of a workflow.
pub(crate) fn workflow_properties() -> Value {
    json!([{
        "propertyName": INPUT, "propertyType": "string",
        "description": "The input to the workflow.", "isRequired": true, "isArray": false,
    }])
}

/// One call of the tool of a workflow.
pub(crate) struct WorkflowToolCall {
    /// The text for the workflow.
    pub(crate) input: String,
    pub(crate) headers: HeaderMap,
}

impl WorkflowToolCall {
    /// Reads the context of the call. No error has a part of it.
    pub(crate) fn read(context: &str) -> Result<Self> {
        let context: Value = serde_json::from_str(context).map_err(|_| invalid(NO_CONTEXT))?;
        let input = context.pointer("/arguments/input").and_then(Value::as_str);
        let input = input.filter(|text| !text.trim().is_empty());
        let input = input.ok_or_else(|| {
            invalid("MCP Tool invocation is missing required 'input' argument of type string.")
        })?;
        Ok(Self {
            input: input.to_owned(),
            headers: headers_of(&context),
        })
    }
}

/// One call of the tool of an agent. `Debug` shows no text of the caller.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct McpCall {
    /// The text for the agent.
    pub query: String,
    /// The conversation. `None`: a new one.
    pub session_id: Option<String>,
    /// The headers of the request, as the host gives them. They can have the key of the function.
    pub headers: HeaderMap,
}

impl McpCall {
    /// Reads the context of the call: a JSON object with `arguments`.
    ///
    /// # Errors
    ///
    /// The text is no JSON, there is no `query`, or the id of the conversation is not valid.
    pub fn read(context: &str) -> Result<Self> {
        // The text of the JSON error can have a part of the arguments.
        let context: Value = serde_json::from_str(context).map_err(|_| invalid(NO_CONTEXT))?;
        let text = |name: &str| {
            let value = context.pointer("/arguments").and_then(|all| all.get(name));
            let text = value.and_then(Value::as_str);
            text.filter(|text| !text.trim().is_empty())
        };
        let query = text(QUERY).ok_or_else(|| {
            invalid("MCP Tool invocation is missing required 'query' argument of type string.")
        })?;
        let session_id = text(SESSION).or_else(|| text(OLD_SESSION));
        if let Some(id) = session_id {
            check_session(id)?;
        }
        Ok(Self {
            query: query.to_owned(),
            session_id: session_id.map(str::to_owned),
            headers: headers_of(&context),
        })
    }
}

fn headers_of(context: &Value) -> HeaderMap {
    let headers = context.pointer("/transport/properties/headers");
    let headers = headers.and_then(Value::as_object).into_iter().flatten();
    let headers = headers.filter_map(|(name, value)| {
        let name = HeaderName::from_bytes(name.as_bytes()).ok()?;
        Some((name, HeaderValue::from_str(value.as_str()?).ok()?))
    });
    headers.collect()
}

impl fmt::Debug for McpCall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("McpCall")
            .field("query_bytes", &self.query.len())
            .field("has_session", &self.session_id.is_some())
            .finish_non_exhaustive()
    }
}

fn invalid(text: &str) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}
