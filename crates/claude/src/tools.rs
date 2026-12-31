//! The tools of the framework as an MCP server inside of this process. Its messages go over the connection to Claude Code.

use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_core::types::{Content, ContentKind, Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{ApprovalQuestion, Tool, ToolContext, ToolError};
use futures_util::FutureExt;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::ApprovalCallback;
use crate::approvals::{Approvals, Gate};
use crate::wire::take_map;

/// The name of the server that has the tools of the framework.
pub const TOOLS_SERVER: &str = "_agent_framework_tools";

/// The name that Claude Code gives to a tool of the framework.
pub(crate) fn full_name(tool: &str) -> String {
    format!("mcp__{TOOLS_SERVER}__{tool}")
}

/// The name of a tool of the framework, when it is one.
pub(crate) fn own_name(full: &str) -> Option<&str> {
    full.strip_prefix("mcp__")?
        .strip_prefix(TOOLS_SERVER)?
        .strip_prefix("__")
}

/// Looks at tools before they go to Claude Code.
///
/// The names stand in a list of rules, so a name must not hold more than a name.
pub(crate) fn check(tools: &[Tool]) -> Result<()> {
    for tool in tools {
        let name = tool.name();
        let is_plain = |letter: char| letter.is_ascii_alphanumeric() || matches!(letter, '_' | '-');
        if name.is_empty() || !name.chars().all(is_plain) {
            let text = format!(
                "Claude Code cannot call a tool with the name '{name}'. Use letters, numbers, '_' and '-', and no tool of another service."
            );
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
    }
    Ok(())
}

pub(crate) struct ToolServer {
    tools: Vec<Tool>,
    callback: Option<ApprovalCallback>,
    approvals: Arc<Approvals>,
    /// What a tool can know about the run.
    context: Mutex<ToolContext>,
    /// The error of a tool that says that it is not safe to go on.
    abort: Mutex<Option<Error>>,
}

impl ToolServer {
    pub(crate) fn new(
        tools: Vec<Tool>,
        callback: Option<ApprovalCallback>,
        approvals: Arc<Approvals>,
    ) -> Self {
        Self {
            tools,
            callback,
            approvals,
            context: Mutex::default(),
            abort: Mutex::default(),
        }
    }

    /// Starts a run.
    pub(crate) fn begin(&self, context: ToolContext) {
        *self.context.lock().unwrap_or_else(PoisonError::into_inner) = context;
    }

    /// The arguments that the program sets in a call of the tool with this full name.
    pub(crate) fn forced(&self, full_name: &str) -> impl Iterator<Item = &str> {
        let name = own_name(full_name);
        let tool = self.tools.iter().find(|tool| Some(tool.name()) == name);
        let forced = tool
            .into_iter()
            .flat_map(|tool| &tool.spec().forced_arguments);
        forced.map(String::as_str)
    }

    /// The error that must end the run.
    pub(crate) fn take_abort(&self) -> Option<Error> {
        self.abort
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    /// Answers one message. A notification has no answer, but the connection wants one.
    pub(crate) async fn answer(&self, mut message: JsonMap) -> Value {
        let Some(id) = message.remove("id") else {
            return json!({ "jsonrpc": "2.0", "result": {} });
        };
        let mut params = take_map(&mut message, "params");
        let result = match message.get("method").and_then(Value::as_str) {
            Some("initialize") => json!({
                "protocolVersion": params.remove("protocolVersion").unwrap_or_else(|| "2025-11-25".into()),
                "capabilities": { "tools": {} },
                "serverInfo": { "name": TOOLS_SERVER, "version": env!("CARGO_PKG_VERSION") },
            }),
            Some("ping") => json!({}),
            Some("tools/list") => {
                json!({ "tools": self.tools.iter().map(describe).collect::<Vec<_>>() })
            }
            Some("tools/call") => self.call(params).await,
            _ => {
                let error = json!({ "code": -32601, "message": "Method not found" });
                return json!({ "jsonrpc": "2.0", "id": id, "error": error });
            }
        };
        json!({ "jsonrpc": "2.0", "id": id, "result": result })
    }

    async fn call(&self, mut params: JsonMap) -> Value {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let Some(tool) = self.tools.iter().find(|tool| tool.name() == name) else {
            return texts(vec![format!("Tool '{name}' not found")], true);
        };
        let id = params
            .get("_meta")
            .and_then(|meta| meta.get("claudecode/toolUseId"));
        let id = id.and_then(Value::as_str).map(str::to_owned);
        let arguments = take_map(&mut params, "arguments");
        if tool.spec().needs_approval
            && let Err(text) = self.gate(tool, id.as_deref(), &arguments).await
        {
            return texts(vec![text], false);
        }
        let mut context = self
            .context
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        context.id = Uuid::new_v4().to_string();
        context.call_id = id.unwrap_or_default();
        // A tool that panics is a tool that failed. The other calls and the run go on.
        let run = AssertUnwindSafe(tool.invoke(arguments, context))
            .catch_unwind()
            .await;
        let run =
            run.unwrap_or_else(|_| Err(ToolError::message("The tool stopped in the middle.")));
        match run {
            Ok(contents) | Err(ToolError::EndRun(Some(contents))) => texts(plain(contents), false),
            Err(error) => texts(vec![format!("Error: {}", self.problem(error))], true),
        }
    }

    /// Asks whether a call may run. The error is the text for Claude.
    async fn gate(
        &self,
        tool: &Tool,
        id: Option<&str>,
        arguments: &JsonMap,
    ) -> std::result::Result<(), String> {
        let name = tool.name();
        let start =
            format!("Tool '{name}' requires human approval (approval_mode='always_require')");
        let Some(callback) = &self.callback else {
            return match self.approvals.gate(id, &full_name(name), arguments) {
                Gate::Open => Ok(()),
                Gate::Refused(text) => Err(text),
                Gate::Unknown => {
                    tracing::warn!(
                        "Denying execution of tool '{name}' (approval_mode='always_require', no callback configured)"
                    );
                    Err(format!(
                        "{start} but no on_function_approval callback is configured on the agent; the request was denied."
                    ))
                }
            };
        };
        let call_id = format!("af-claude-approval::{name}");
        let question = ApprovalQuestion::new(tool.spec(), call_id, arguments.clone());
        let answer = AssertUnwindSafe(callback(question)).catch_unwind().await;
        if matches!(answer, Ok(Ok(true))) {
            return Ok(());
        }
        if !matches!(answer, Ok(Ok(false))) {
            tracing::error!(
                "on_function_approval callback raised for tool '{name}'; denying execution."
            );
        }
        tracing::warn!(
            "Denying execution of tool '{name}' (approval_mode='always_require', callback denied)"
        );
        Err(format!("{start} and the request was denied."))
    }

    /// The text of an error for Claude.
    fn problem(&self, error: ToolError) -> String {
        match error {
            ToolError::Failed(error) => error.message().to_owned(),
            ToolError::InvalidArguments(error) => {
                format!("{error} {}", error.detail).trim_end().to_owned()
            }
            ToolError::Refused(text) => text,
            ToolError::Abort(error) => {
                *self.abort.lock().unwrap_or_else(PoisonError::into_inner) = Some(error);
                "The run ends.".to_owned()
            }
            ToolError::NeedsInput(_) => {
                "The tool needs a person, and Claude Code cannot wait for one here.".to_owned()
            }
            _ => "The tool ended the run.".to_owned(),
        }
    }
}

fn describe(tool: &Tool) -> Value {
    let spec = tool.spec();
    json!({
        "name": spec.name,
        "description": spec.description,
        "inputSchema": input_schema(&spec.parameters),
    })
}

/// The schema of the arguments. Claude Code wants an object with properties.
fn input_schema(parameters: &Value) -> Value {
    let mut schema = parameters.as_object().cloned().unwrap_or_default();
    schema.insert("type".to_owned(), "object".into());
    let properties = schema.entry("properties").or_insert(Value::Null);
    if !properties.is_object() {
        *properties = json!({});
    }
    schema.into()
}

/// The texts of a result. Claude Code takes nothing else from a tool of the framework.
fn plain(contents: Vec<Content>) -> Vec<String> {
    let mut texts = Vec::new();
    for content in contents {
        match content.kind {
            ContentKind::Text(text) if !text.text.is_empty() => texts.push(text.text),
            ContentKind::Data(_) | ContentKind::Uri(_) => tracing::warn!(
                "Claude Agent SDK does not support rich content (images, audio) in tool results. Rich content items will be omitted."
            ),
            _ => {}
        }
    }
    texts
}

fn texts(mut texts: Vec<String>, is_error: bool) -> Value {
    if texts.is_empty() {
        texts.push(String::new());
    }
    let block = |text: String| json!({ "type": "text", "text": text });
    let blocks: Vec<_> = texts.into_iter().map(block).collect();
    json!({ "content": blocks, "isError": is_error })
}
