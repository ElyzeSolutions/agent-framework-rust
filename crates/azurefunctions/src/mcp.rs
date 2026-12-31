//! An agent as a tool of the MCP server of the app.

use std::fmt;

use agent_framework_core::types::{Error, ErrorKind, Result};
use serde_json::{Value, json};

use crate::request::check_session;

const QUERY: &str = "query";
const SESSION: &str = "sessionId";
/// The name of older callers. The tool does not show it.
const OLD_SESSION: &str = "threadId";

/// The arguments of the tool, as the host wants them.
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

/// One call of the tool of an agent. `Debug` shows no text of the caller.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct McpCall {
    /// The text for the agent.
    pub query: String,
    /// The conversation. `None`: a new one.
    pub session_id: Option<String>,
}

impl McpCall {
    /// Reads the context of the call: a JSON object with `arguments`.
    ///
    /// # Errors
    ///
    /// The text is no JSON, there is no `query`, or the id of the conversation is not valid.
    pub fn read(context: &str) -> Result<Self> {
        // The text of the JSON error can have a part of the arguments.
        let context: Value =
            serde_json::from_str(context).map_err(|_| invalid("Invalid MCP context format."))?;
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
        })
    }
}

impl fmt::Debug for McpCall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("McpCall")
            .field("query_bytes", &self.query.len())
            .field("has_session", &self.session_id.is_some())
            .finish()
    }
}

fn invalid(text: &str) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}
