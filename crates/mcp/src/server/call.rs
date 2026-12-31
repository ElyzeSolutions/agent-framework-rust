//! Calls of tools and prompts.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use agent_framework_core::Values;
use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::types::{Content, Error, ErrorKind, JsonMap, Result};
use tracing::{Instrument as _, Span};

use super::Core;
use super::connection::{Connection, Open};
use super::open::failed;
use super::settings::{Settings, ToolsFor};
use crate::arguments::META;
use crate::link::{McpRequest, NamedRequest, in_time};
use crate::questions::{Asker, Run};
use crate::result::{
    Budget, FailedResult, HOST_PAYLOAD, SECURITY_META, is_failure, joined_text, label_of,
    limit_text, prompt_text, take_host_properties, tool_contents,
};
use crate::trace::Subject;
use crate::{
    ApprovalRule, Completion, CompletionRequest, McpError, RemoteKind, RemoteTool, arguments,
    questions, tasks,
};

/// What a person must know about the error of [`may_need_old_task`].
const OLD_TASK: &str = " (A server with protocol 2025-11-25 answers so when the tool runs only as a task of that protocol. This client \
                        cannot start such a task.)";

/// The result of a tool as the server gave it.
pub(crate) struct Called(JsonMap);

impl Called {
    /// The security label that the server gave the result.
    pub(crate) fn label(&self) -> Option<serde_json::Value> {
        label_of(&self.0)
    }

    /// The contents for the model. `keep` gets what is only for the program.
    ///
    /// A failure of the tool is an error, and the program still gets the whole result.
    pub(crate) fn into_contents(
        self,
        settings: &Settings,
        budget: &Budget,
        mut keep: impl FnMut(String, serde_json::Value),
    ) -> Result<Vec<Content>> {
        let mut result = self.0;
        for (key, value) in
            take_host_properties(&mut result, settings.max_host_payload_bytes, budget)
        {
            keep(key, value);
        }
        contents(settings, result)
    }

    pub(crate) fn into_json(self) -> JsonMap {
        self.0
    }

    /// The contents for a program that calls the tool itself.
    pub(crate) fn into_plain_contents(self, settings: &Settings) -> Result<Vec<Content>> {
        contents(settings, self.0)
    }
}

fn contents(settings: &Settings, result: JsonMap) -> Result<Vec<Content>> {
    let mut contents = match &settings.parse_result {
        Some(parse) => without_marks(parse(&result)?),
        None => tool_contents(&result, settings.result_content),
    };
    if let Some(limit) = settings.max_result_chars {
        limit_text(&mut contents, limit.get());
    }
    if is_failure(&result) {
        let error = Error::new(ErrorKind::ToolExecution, joined_text(&contents));
        return Err(error.with_detail(FailedResult::new(result)));
    }
    Ok(contents)
}

/// Only this crate says what came from the server. A function of the program that copies such a mark must not make it look real.
fn without_marks(mut contents: Vec<Content>) -> Vec<Content> {
    for content in &mut contents {
        for key in [META, HOST_PAYLOAD, SECURITY_META] {
            content.additional_properties.remove(key);
        }
    }
    contents
}

/// A tool as a run has it. The server can list it in another way by now.
#[derive(Clone, Copy)]
pub(crate) struct Listed<'a> {
    pub(crate) remote: &'a RemoteTool,
    pub(crate) principal: Option<&'a str>,
    pub(crate) needs_approval: bool,
}

/// How a call ended that did not work.
enum Failure {
    /// The connection was gone before the server saw the request.
    NotSent(McpError),
    Final(Error),
}

impl Core {
    /// Calls a tool. `listed` is the tool of a run; without one the tool is looked up in the list.
    pub(crate) async fn call_tool(
        self: &Arc<Self>,
        name: &str,
        listed: Option<Listed<'_>>,
        given: JsonMap,
        run: Run<'_>,
    ) -> Result<Called> {
        let values = run.values;
        if !self.settings.load_tools {
            return Err(Error::new(
                ErrorKind::ToolExecution,
                "Tools are not loaded for this server, please set load_tools=True in the constructor.",
            ));
        }
        let span = self.trace.span("tools/call", Subject::Tool(name));
        // In a box, so that the future of the program stays small.
        let call = Box::pin(async {
            let connection = self.connection(values).await?;
            let mut known = None;
            if let Some(listed) = listed {
                self.check_listed(&connection, listed).await?;
            } else {
                // The schema says which arguments may go to the server.
                self.load_missing(&connection, &[RemoteKind::Tool]).await?;
                known = connection.catalog().find(RemoteKind::Tool, name);
            }
            let remote = listed.map(|listed| listed.remote).or(known.as_deref());
            let rules = &self.settings.arguments;
            let request = NamedRequest {
                name: name.to_owned(),
                arguments: rules.for_tool(name, remote, values, given)?,
                meta: arguments::meta(values, self.settings.trace_context.as_ref(), &span, remote)?,
                answers: None,
            };
            let request = McpRequest::CallTool(request);
            let result = self
                .send_twice(&connection, &request, "tool", name, run)
                .await?;
            // The newest list says what a result must be, also for a run that has the tool from an older one.
            let now = connection.catalog().find(RemoteKind::Tool, name);
            if let Some(remote) = now.as_deref().or(remote).filter(|_| !is_failure(&result)) {
                let check = remote.check_result(&result);
                in_time(self.settings.request_timeout, check)
                    .await
                    .map_err(|cause| self.failed("tool", name, cause))?;
            }
            Ok(result)
        });
        let result = self.traced(values, &span, call).await?;
        if is_failure(&result) {
            let text = joined_text(&tool_contents(&result, self.settings.result_content));
            let telemetry = Telemetry::of(values);
            self.trace.fail(telemetry, &span, "tool_error", &text);
        }
        Ok(Called(result))
    }

    /// Checks that the tool of a run is still for this person, and that it still runs without a yes when it did before.
    async fn check_listed(
        self: &Arc<Self>,
        connection: &Arc<Connection>,
        listed: Listed<'_>,
    ) -> Result<()> {
        if self.settings.tools_for == ToolsFor::OnePerson
            && listed.principal != connection.principal.as_deref()
        {
            return Err(failed(
                "Cannot reuse an MCP tool discovered for a different caller identity.",
            ));
        }
        // When only tools are left, no list is kept, and the tool stays as the program got it.
        if listed.needs_approval
            || !matches!(self.settings.approval, ApprovalRule::Decide(_))
            || self.is_abandoned.load(Ordering::Acquire)
        {
            return Ok(());
        }
        self.load_missing(connection, &[RemoteKind::Tool]).await?;
        let name = listed.remote.remote_name();
        let Some(now) = connection.catalog().find(RemoteKind::Tool, name) else {
            return Err(failed(format!(
                "The MCP server does not list the tool '{name}' any more."
            )));
        };
        if self.settings.approval.is_needed(&now)? {
            return Err(failed(format!(
                "The approval policy of the MCP tool '{name}' changed; refresh the tools before invoking."
            )));
        }
        Ok(())
    }

    /// Fills a prompt and gives its text and the security label of the server. A text that the program cannot read is an error of its
    /// own, because the label counts for this error too. `listed` is the prompt of a run, as in [`call_tool`](Self::call_tool).
    pub(crate) async fn get_prompt(
        self: &Arc<Self>,
        name: &str,
        listed: Option<&RemoteTool>,
        given: JsonMap,
        values: &Values,
    ) -> Result<(Result<String>, Option<serde_json::Value>)> {
        if !self.settings.load_prompts {
            return Err(Error::new(
                ErrorKind::ToolExecution,
                "Prompts are not loaded for this server, please set load_prompts=True in the constructor.",
            ));
        }
        let span = self.trace.span("prompts/get", Subject::Prompt(name));
        let call = Box::pin(async {
            let connection = self.connection(values).await?;
            let rules = &self.settings.arguments;
            let mut known = None;
            if listed.is_none() && !rules.forced.is_empty() {
                // The list says whether the prompt has an argument that only the program may give.
                self.load_missing(&connection, &[RemoteKind::Prompt])
                    .await?;
                known = connection.catalog().find(RemoteKind::Prompt, name);
            }
            let remote = listed.or(known.as_deref());
            let request = McpRequest::GetPrompt(NamedRequest {
                name: name.to_owned(),
                arguments: rules.for_prompt(name, remote, values, given)?,
                meta: None,
                answers: None,
            });
            self.send_twice(&connection, &request, "prompt", name, Run::new(values))
                .await
        });
        let result = self.traced(values, &span, call).await?;
        let text = match &self.settings.parse_prompt {
            Some(parse) => parse(&result),
            None => Ok(prompt_text(&result)),
        };
        Ok((text.map(|text| self.limited(text)), label_of(&result)))
    }

    /// A text for the model, cut at the limit of the settings.
    fn limited(&self, text: String) -> String {
        let Some(limit) = self.settings.max_result_chars else {
            return text;
        };
        let mut contents = vec![Content::text(text)];
        limit_text(&mut contents, limit.get());
        joined_text(&contents)
    }

    /// Reads a resource. The result is JSON of the protocol.
    pub(crate) async fn read_resource(
        self: &Arc<Self>,
        uri: &str,
        values: &Values,
    ) -> Result<JsonMap> {
        let request = McpRequest::ReadResource {
            uri: uri.to_owned(),
            is_fresh: false,
            answers: None,
        };
        self.send(&request, "resource", uri, values).await
    }

    /// Asks for values of an argument.
    pub(crate) async fn complete(
        self: &Arc<Self>,
        request: &CompletionRequest,
        values: &Values,
    ) -> Result<Completion> {
        let argument = request.argument.as_str();
        let request = McpRequest::Complete(request.clone());
        let result = self
            .send(&request, "completion of", argument, values)
            .await?;
        Ok(Completion::read(result))
    }

    /// Sends a request that is no call of a tool or a prompt. The words are for errors.
    pub(crate) async fn send(
        self: &Arc<Self>,
        request: &McpRequest,
        noun: &str,
        name: &str,
        values: &Values,
    ) -> Result<JsonMap> {
        // The name is not in the span: an address can have an id of a customer.
        let span = self.trace.span(request.method(), Subject::Nothing);
        let call = Box::pin(async {
            let connection = self.connection(values).await?;
            self.send_twice(&connection, request, noun, name, Run::new(values))
                .await
        });
        self.traced(values, &span, call).await
    }

    async fn traced<T>(
        &self,
        values: &Values,
        span: &Span,
        work: impl Future<Output = Result<T>>,
    ) -> Result<T> {
        let result = work.instrument(span.clone()).await;
        if let Err(error) = &result {
            self.trace.fail_with(Telemetry::of(values), span, error);
        }
        result
    }

    /// Sends a request. When the server did not see it, it goes out one more time over a new connection.
    async fn send_twice(
        self: &Arc<Self>,
        connection: &Arc<Connection>,
        request: &McpRequest,
        noun: &str,
        name: &str,
        run: Run<'_>,
    ) -> Result<JsonMap> {
        let closes = connection.closes();
        let open = self.open(connection).await?;
        self.reload_old_lists(connection, &open);
        match self.send_once(&open, request, noun, name, run).await {
            Ok(result) => return Ok(result),
            Err(Failure::Final(error)) => return Err(error),
            Err(Failure::NotSent(cause)) => {
                let operation = format!("{noun} call");
                self.recover(connection, &open, closes, &operation, cause)
                    .await?;
            }
        }
        let open = self.open(connection).await?;
        let result = match self.send_once(&open, request, noun, name, run).await {
            Ok(result) => Ok(result),
            Err(Failure::Final(error)) => Err(error),
            Err(Failure::NotSent(cause)) => return Err(lost(noun, name, cause)),
        };
        // After the call, because a list that fails can end the new connection too.
        self.reload_old_lists(connection, &open);
        result
    }

    async fn send_once(
        &self,
        open: &Arc<Open>,
        request: &McpRequest,
        noun: &str,
        name: &str,
        run: Run<'_>,
    ) -> Result<JsonMap, Failure> {
        let result = self.send_and_follow(open, request, run).await;
        result.map_err(|cause| match cause {
            McpError::Closed => Failure::NotSent(cause),
            // The server can have done the work. Only the program knows whether a second call is safe.
            McpError::Lost => Failure::Final(lost(noun, name, cause)),
            // The server wrote this text for the caller.
            McpError::Rpc { ref message, .. } => {
                let mut message = self.limited(message.clone());
                if matches!(request, McpRequest::CallTool(_)) && may_need_old_task(open, &cause) {
                    message.push_str(OLD_TASK);
                }
                Failure::Final(self.explained(cause, ErrorKind::ToolExecution, message))
            }
            cause => Failure::Final(self.failed(noun, name, cause)),
        })
    }

    fn failed(&self, noun: &str, name: &str, cause: McpError) -> Error {
        let text = self.limited(format!("Failed to call {noun} '{name}': {cause}."));
        cause.into_error(ErrorKind::ToolExecution, text)
    }

    /// Sends a request and waits for its end, also when the server runs it as a task.
    async fn send_and_follow(
        &self,
        open: &Arc<Open>,
        request: &McpRequest,
        run: Run<'_>,
    ) -> Result<JsonMap, McpError> {
        let _in_use = open.in_use.read().await;
        let asker = Asker {
            host: &open.host,
            run,
            limit: self.settings.request_timeout,
        };
        let result = questions::request(&*open.link, asker, request.clone()).await?;
        if !tasks::is_task(&result) {
            return Ok(result);
        }
        let (Some(id), Some(options)) = (tasks::created(&result), &self.settings.tasks) else {
            let text = "The server started a task that this client did not offer or cannot follow";
            return Err(McpError::Other(text.into()));
        };
        let end = tasks::follow(&open.link, asker, options, &result, id).await;
        end.map_err(McpError::after_start)
    }
}

/// Protocol 2025-11-25 has tools that run only as a task of that protocol. Its servers refuse another call of such a tool with the code
/// for an unknown method. The SDK does not tell from the list which tools these are.
fn may_need_old_task(open: &Open, cause: &McpError) -> bool {
    let version = open.link.facts().protocol_version.as_deref();
    version == Some("2025-11-25") && cause.is_unknown_method()
}

fn lost(noun: &str, name: &str, cause: McpError) -> Error {
    let text = format!("Failed to call {noun} '{name}' - connection lost.");
    cause.into_error(ErrorKind::ToolExecution, text)
}
