//! `InvokeMcpTool`: the handler of the program calls a tool of an MCP server, with or without a question to a person before.

mod binding;
mod output;

use std::collections::BTreeSet;
use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result, shown_arguments};
use agent_framework_workflows::{DataType, WorkflowData};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::approval::ToolApprovalResponse;
use super::fields::Fields;
use super::http::{connection, headers, optional, pairs};
use super::term::Term;
use super::tool::{arguments, values};
use crate::mcp::{McpToolHandler, McpToolInvocation};
use crate::value::Value;
use crate::workflow::{Action, Asking, Call, Services, Step};
use output::Output;

/// The question whether a tool of an MCP server can run. Answer it with a [`ToolApprovalResponse`].
///
/// After a yes the server gets these arguments, but for the ones that the program sets, see
/// [`shown_arguments`](Self::shown_arguments). The headers are not a part of the question, because they can hold a secret.
/// When their values change until the answer, the workflow asks again.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct McpToolApprovalRequest {
    /// The id of the question. The run of the workflow uses the same one.
    pub request_id: String,
    /// The name of the tool on the server.
    pub tool_name: String,
    /// The address of the server.
    pub server_url: String,
    /// A name of the server for people.
    #[serde(default)]
    pub server_label: Option<String>,
    /// The arguments of the call.
    pub arguments: JsonMap,
    /// The names of the arguments that the program sets when the tool has them. Their values in `arguments` do not go out.
    ///
    /// `None`: the handler does not say it, so the program can change each argument. See [`McpToolHandler::forced_arguments`].
    #[serde(default)]
    pub forced_arguments: Option<BTreeSet<String>>,
    /// The names of the headers that go out, sorted.
    #[serde(default)]
    pub header_names: Vec<String>,
    /// The name of the connection of the program.
    #[serde(default)]
    pub connection_name: Option<String>,
    /// The conversation that gets the result.
    #[serde(default)]
    pub conversation_id: Option<String>,
    /// Shows later whether the headers are still the same. It says nothing about their values.
    #[serde(default)]
    pub header_binding: Option<String>,
}

impl McpToolApprovalRequest {
    /// What a screen must say below the arguments when the handler does not name the ones that the program sets.
    pub const CAN_CHANGE: &str =
        "The program can change these arguments before they go to the server.";

    /// The arguments for a screen. One that the program sets has the text
    /// [`SET_BY_THE_PROGRAM`](agent_framework_core::types::SET_BY_THE_PROGRAM) in place of its value.
    #[must_use]
    pub fn shown_arguments(&self) -> JsonMap {
        let forced = self.forced_arguments.iter().flatten();
        shown_arguments(self.arguments.clone(), forced)
    }

    /// What a person must know about these arguments. `None`: they go out as [`shown_arguments`](Self::shown_arguments) shows them.
    #[must_use]
    pub const fn note(&self) -> Option<&'static str> {
        match self.forced_arguments {
            None => Some(Self::CAN_CHANGE),
            Some(_) => None,
        }
    }
}

impl WorkflowData for McpToolApprovalRequest {
    fn data_type() -> DataType {
        DataType::named("mcp_tool_approval_request")
    }
}

/// Calls one tool of a server.
pub(super) struct CallServer {
    handler: Arc<dyn McpToolHandler>,
    server_url: Term,
    tool_name: Term,
    server_label: Term,
    arguments: Vec<(String, Term)>,
    headers: Vec<(String, Term)>,
    connection: Term,
    needs_approval: Term,
    conversation: Term,
    output: Output,
}

impl CallServer {
    /// Reads the fields of the action.
    pub(super) fn read(fields: Fields<'_>, services: &Services) -> Result<Self> {
        let handler = services.mcp.as_ref().ok_or_else(|| {
            let text = format!(
                "Workflow defines InvokeMcpTool '{}' but no mcp_tool_handler was supplied to WorkflowFactory",
                fields.id
            );
            Error::new(ErrorKind::WorkflowValidation, text)
        })?;
        Ok(Self {
            handler: Arc::clone(handler),
            server_url: fields.term_or_blank("serverUrl"),
            tool_name: fields.term_or_blank("toolName"),
            server_label: fields.term_or_blank("serverLabel"),
            arguments: arguments(fields),
            headers: pairs(fields, "headers")?,
            connection: connection(fields),
            needs_approval: fields.term_or_blank("requireApproval"),
            conversation: fields.term_or_blank("conversationId"),
            output: Output::read(fields)?,
        })
    }

    fn invocation(&self, call: &Call) -> Result<McpToolInvocation> {
        Ok(McpToolInvocation {
            server_url: needed(&self.server_url, "serverUrl", call)?,
            tool_name: needed(&self.tool_name, "toolName", call)?,
            server_label: optional(&self.server_label, call)?,
            arguments: values(&self.arguments, call)?,
            headers: headers(&self.headers, call)?,
            connection_name: optional(&self.connection, call)?,
            is_approved: false,
        })
    }

    /// Asks the outside. The answer belongs to these values, whatever the state says then.
    async fn ask(
        &self,
        call: &Call,
        invocation: McpToolInvocation,
        conversation: Option<String>,
    ) -> Result<()> {
        let forced_arguments = self.handler.forced_arguments(invocation.clone()).await?;
        let request_id = Uuid::new_v4().to_string();
        let headers = &invocation.headers;
        let header_binding = (!headers.is_empty())
            .then(|| binding::bind(&call.ctx, &request_id, headers))
            .transpose()?;
        let mut header_names: Vec<_> = headers.iter().map(|(name, _)| name.clone()).collect();
        header_names.sort();
        let question = McpToolApprovalRequest {
            request_id: request_id.clone(),
            tool_name: invocation.tool_name,
            server_url: invocation.server_url,
            server_label: invocation.server_label,
            arguments: invocation.arguments,
            forced_arguments,
            header_names,
            connection_name: invocation.connection_name,
            conversation_id: conversation,
            header_binding,
        };
        call.ctx
            .ask_with_id::<_, ToolApprovalResponse>(&request_id, question);
        Ok(())
    }

    async fn call(
        &self,
        call: &mut Call,
        invocation: McpToolInvocation,
        conversation: Option<&str>,
    ) -> Result<()> {
        // A mistake in the formula must show before the tool does anything.
        let is_shown = self.output.is_shown(call)?;
        let result = self.handler.invoke_tool(invocation).await?;
        self.output.keep(call, result, is_shown, conversation)
    }
}

/// A text that must be there.
fn needed(term: &Term, name: &str, call: &Call) -> Result<String> {
    match term.value(&call.state)? {
        Value::Text(text) if !text.is_empty() => Ok(text),
        _ => Err(super::invalid(format!(
            "The '{name}' of an MCP tool has no text"
        ))),
    }
}

/// True for a yes, also as a text.
fn is_yes(value: &Value) -> bool {
    match value {
        Value::Text(text) => {
            let text = text.trim();
            ["true", "1", "yes"]
                .iter()
                .any(|yes| text.eq_ignore_ascii_case(yes))
        }
        value => value.is_truthy(),
    }
}

impl Action for CallServer {
    async fn run(&self, call: &mut Call) -> Result<Option<Step>> {
        let invocation = self.invocation(call)?;
        let conversation = optional(&self.conversation, call)?;
        if is_yes(&self.needs_approval.value(&call.state)?) {
            self.ask(call, invocation, conversation).await?;
            return Ok(None);
        }
        self.call(call, invocation, conversation.as_deref()).await?;
        Ok(Some(Step::Done))
    }
}

impl Asking<McpToolApprovalRequest, ToolApprovalResponse> for CallServer {
    async fn resume(
        &self,
        call: &mut Call,
        question: McpToolApprovalRequest,
        answer: ToolApprovalResponse,
    ) -> Result<Option<Step>> {
        if !answer.approved {
            let text = "MCP tool invocation was not approved by user.";
            self.output.keep_error(call, text)?;
            return Ok(Some(Step::Done));
        }
        let headers = headers(&self.headers, call)?;
        let is_same = headers.is_empty() && question.header_names.is_empty()
            || binding::is_same(
                &call.ctx,
                &question.request_id,
                &headers,
                question.header_binding.as_deref(),
            )?;
        let invocation = McpToolInvocation {
            server_url: question.server_url,
            tool_name: question.tool_name,
            server_label: question.server_label,
            arguments: question.arguments,
            headers,
            connection_name: question.connection_name,
            is_approved: is_same,
        };
        let conversation = question.conversation_id;
        if !is_same {
            tracing::warn!(
                "The headers of an MCP call changed after the question, so it is asked again"
            );
            self.ask(call, invocation, conversation).await?;
            return Ok(None);
        }
        self.call(call, invocation, conversation.as_deref()).await?;
        Ok(Some(Step::Done))
    }
}
