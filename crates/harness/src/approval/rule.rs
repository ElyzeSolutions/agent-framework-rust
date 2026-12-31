//! A standing approval: the calls that a person allowed for the rest of the session.

use std::collections::BTreeMap;

use agent_framework_core::types::{
    Error, ErrorKind, FunctionCall, JsonMap, Result, canonical_json,
};
use serde::{Deserialize, Serialize};

/// Allows all later calls of one tool, or only the ones with the same arguments.
///
/// It is exact. A rule for a tool of the program never allows a tool with the same name that runs at the provider of the model, and a
/// rule for a tool of one server never allows the one of another server. A rule knows only the name: a new version of the tool, or a
/// tool of another agent with the same session, has the old right.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename = "tool_approval_rule", try_from = "Saved")]
pub struct ToolApprovalRule {
    tool_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    arguments: Option<BTreeMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    server_label: Option<String>,
}

/// The form in JSON. The Python version does not always write the type.
#[derive(Deserialize)]
struct Saved {
    tool_name: String,
    #[serde(default)]
    arguments: Option<BTreeMap<String, String>>,
    #[serde(default)]
    server_label: Option<String>,
}

impl TryFrom<Saved> for ToolApprovalRule {
    type Error = Error;

    fn try_from(saved: Saved) -> Result<Self> {
        let mut rule = Self::new(saved.tool_name)?;
        rule.arguments = saved.arguments;
        rule.server_label = saved.server_label;
        Ok(rule)
    }
}

impl ToolApprovalRule {
    /// Allows each call of this tool of the program. White space in the name counts.
    ///
    /// # Errors
    ///
    /// The name is blank.
    pub fn new(tool_name: impl Into<String>) -> Result<Self> {
        let tool_name = tool_name.into();
        if tool_name.trim().is_empty() {
            let text = "Tool approval rule tool_name must be a non-empty string.";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        Ok(Self {
            tool_name,
            arguments: None,
            server_label: None,
        })
    }

    /// Allows only calls with exactly these arguments. An empty object means a call without arguments.
    #[must_use]
    pub fn with_arguments(mut self, arguments: &JsonMap) -> Self {
        self.arguments = Some(texts(arguments));
        self
    }

    /// Allows only the tool of this server, which runs at the provider of the model.
    #[must_use]
    pub fn with_server(mut self, label: impl Into<String>) -> Self {
        self.server_label = Some(label.into());
        self
    }

    /// The rule for later calls that are like this one.
    pub(super) fn of_call(call: &FunctionCall, scope: ApprovalScope) -> Result<Self> {
        let mut rule = Self::new(call.name.as_str())?;
        rule.server_label = server_of(call).map(str::to_owned);
        Ok(match scope {
            ApprovalScope::Tool => rule,
            ApprovalScope::ToolWithArguments => rule.with_arguments(&call.arguments_map()),
        })
    }

    /// The name of the tool.
    #[must_use]
    pub fn tool_name(&self) -> &str {
        &self.tool_name
    }

    /// The arguments, each one as its JSON text. `None`: all calls of the tool.
    #[must_use]
    pub fn arguments(&self) -> Option<&BTreeMap<String, String>> {
        self.arguments.as_ref()
    }

    /// The server of a tool that runs at the provider of the model.
    #[must_use]
    pub fn server_label(&self) -> Option<&str> {
        self.server_label.as_deref()
    }

    /// True when a person allowed this call.
    #[must_use]
    pub fn matches(&self, call: &FunctionCall) -> bool {
        self.tool_name == call.name
            && self.server_label.as_deref() == server_of(call)
            && self
                .arguments
                .as_ref()
                .is_none_or(|arguments| *arguments == texts(&call.arguments_map()))
    }
}

/// For which later calls a yes is valid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ApprovalScope {
    /// All calls of the tool.
    Tool,
    /// Calls of the tool with the same arguments.
    ToolWithArguments,
}

/// Each argument as a text that can be compared.
fn texts(arguments: &JsonMap) -> BTreeMap<String, String> {
    arguments
        .iter()
        .map(|(name, value)| (name.clone(), canonical_json(value)))
        .collect()
}

/// The server of a call that runs at the provider. Without a name it is still not a call of the program.
fn server_of(call: &FunctionCall) -> Option<&str> {
    call.hosted
        .then(|| call.server_name.as_deref().unwrap_or_default())
}
