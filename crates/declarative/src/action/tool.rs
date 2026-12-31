//! `InvokeFunctionTool`: runs a tool of the program, with or without a question to a person before.

mod host;

use std::collections::{BTreeMap, BTreeSet};
use std::future::ready;
use std::sync::Arc;

use agent_framework_core::types::{Content, JsonMap, Message, Result, Role, SET_BY_THE_PROGRAM};
use agent_framework_core::{StateId, Tool, ToolContext, ToolError, ToolRunner};
use agent_framework_workflows::{DataType, WorkflowData};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub use self::host::{FunctionCallRequest, FunctionCallResponse};
use super::agent::{add, auto_send};
use super::approval::ToolApprovalResponse;
use super::fields::Fields;
use super::term::Term;
use crate::message;
use crate::value::{Record, Value};
use crate::workflow::{Action, Asking, Call, Services, Step};

/// The question whether a tool can run. Answer it with a [`ToolApprovalResponse`]. After a yes the tool gets exactly these arguments.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolApprovalRequest {
    /// The id of the question. The run of the workflow uses the same one.
    pub request_id: String,
    /// The name of the tool in the definition.
    pub function_name: String,
    /// The arguments of the call.
    pub arguments: JsonMap,
    /// The arguments that the program sets when the tool runs. Their values in `arguments` do not go out, so show a person
    /// [`shown_arguments`](Self::shown_arguments).
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub forced_arguments: BTreeSet<String>,
}

impl ToolApprovalRequest {
    /// The arguments for a screen. One that the program sets has the text [`SET_BY_THE_PROGRAM`] in place of its value.
    #[must_use]
    pub fn shown_arguments(&self) -> JsonMap {
        let forced = self.forced_arguments.iter();
        let forced = forced.map(|name| (name.clone(), SET_BY_THE_PROGRAM.into()));
        let mut shown = self.arguments.clone();
        shown.extend(forced);
        shown
    }
}

impl WorkflowData for ToolApprovalRequest {
    fn data_type() -> DataType {
        DataType::named("tool_approval_request")
    }
}

/// Calls one tool.
pub(super) struct CallTool {
    /// The id of the action, for errors.
    id: String,
    tools: Arc<BTreeMap<String, Tool>>,
    name: Term,
    arguments: Vec<(String, Term)>,
    needs_approval: Term,
    messages: Option<String>,
    result: Option<String>,
    /// True shows the result to the user.
    auto_send: Term,
    /// The conversation that gets the result, too.
    conversation: Term,
}

/// What a tool gave, or why it gave nothing.
type Outcome = Result<Value, String>;

impl CallTool {
    /// Reads `functionName`, `arguments`, `requireApproval`, `conversationId`, and `output` with `result`, `messages` and `autoSend`.
    pub(super) fn read(fields: Fields<'_>, services: &Services) -> Result<Self> {
        let output = fields.inner("output");
        let read = |name| match output {
            Some(output) => output.short_variable(name),
            None => Ok(None),
        };
        Ok(Self {
            id: fields.id.to_owned(),
            tools: Arc::clone(&services.tools),
            name: fields.term_or_blank("functionName"),
            arguments: arguments(fields),
            needs_approval: fields.term_or_blank("requireApproval"),
            messages: read("messages")?,
            result: read("result")?,
            auto_send: auto_send(output),
            conversation: fields.term_or_blank("conversationId"),
        })
    }

    fn keep(&self, call: &mut Call, result: Value, messages: Value) -> Result<()> {
        if let Some(path) = &self.messages {
            call.state.set(path, messages)?;
        }
        if let Some(path) = &self.result {
            call.state.set(path, result)?;
        }
        Ok(())
    }

    /// Runs the tool, or gives the call to the host and waits.
    async fn call(&self, call: &mut Call, name: &str, arguments: JsonMap) -> Result<Option<Step>> {
        let is_host = |tool: &&Tool| matches!(tool.runner(), ToolRunner::Host);
        let host = self.tools.get(name).filter(is_host);
        let arguments = match host.map(|tool| tool.check_arguments(arguments.clone())) {
            None => return self.run_here(call, name, arguments).await,
            Some(Ok(arguments)) => arguments,
            Some(Err(error)) => {
                let outcome = outcome(Err(error))?;
                self.finish(
                    call,
                    (name, &Uuid::new_v4().to_string()),
                    &arguments,
                    outcome,
                )?;
                return Ok(Some(Step::Done));
            }
        };
        let question = FunctionCallRequest {
            request_id: Uuid::new_v4().to_string(),
            function_name: name.to_owned(),
            arguments,
        };
        let id = question.request_id.clone();
        call.ctx
            .ask_with_id::<_, FunctionCallResponse>(&id, question);
        Ok(None)
    }

    /// Runs the tool. Its failure is a value of the workflow, not an error of the run.
    async fn run_here(
        &self,
        call: &mut Call,
        name: &str,
        arguments: JsonMap,
    ) -> Result<Option<Step>> {
        // A mistake in the formulas must show before the tool does anything.
        self.auto_send.value(&call.state)?;
        self.conversation.value(&call.state)?;
        let call_id = Uuid::new_v4().to_string();
        let outcome = match self.tools.get(name) {
            Some(tool) => {
                let context = ToolContext {
                    values: call.ctx.values()?,
                    id: call_id.clone(),
                    call_id: call_id.clone(),
                    ..ToolContext::default()
                };
                outcome(tool.invoke_raw(arguments.clone(), context).await)?
            }
            None => Err(format!("Function '{name}' not found in registry")),
        };
        self.finish(call, (name, &call_id), &arguments, outcome)?;
        Ok(Some(Step::Done))
    }

    /// Writes what the function gave to all its places. The function has its name and the id of its call.
    fn finish(
        &self,
        call: &mut Call,
        (name, call_id): (&str, &str),
        arguments: &JsonMap,
        outcome: Outcome,
    ) -> Result<()> {
        let is_shown = self.auto_send.value(&call.state)?.is_truthy();
        let conversation = self.conversation.text(&call.state)?;
        let value = match outcome {
            Ok(value) => value,
            Err(error) => {
                // The error can hold data of the user, so the log has only the names.
                tracing::error!(action = %self.id, function = name, "The function gave no result");
                return self.keep(call, failure(error), Value::Table(Vec::new()));
            }
        };
        let text = value.to_text().into_owned();
        let shown = serde_json::to_string(arguments)?;
        let asked = Message::new(
            Role::ASSISTANT,
            vec![Content::function_call(call_id, name, shown)],
        );
        let answered = Message::new(
            Role::TOOL,
            vec![Content::function_result(call_id, text.as_str())],
        );
        let messages = vec![message::to_value(&asked)?, message::to_value(&answered)?];
        if !conversation.is_empty() && !text.is_empty() {
            // The model did not ask for this call, so the result is not one of a tool: a service would refuse it.
            let text = format!("[Function {name} result]: {text}");
            add(call, Some(&conversation), &Message::user(text))?;
        }
        if is_shown && !value.is_blank() {
            call.ctx.output(text);
        }
        self.keep(call, value, Value::Table(messages))
    }
}

/// The arguments of a tool. A value that is no map gives none, as in Python.
pub(super) fn arguments(fields: Fields<'_>) -> Vec<(String, Term)> {
    match fields.get("arguments") {
        None => return Vec::new(),
        Some(Value::Record(_)) => {}
        Some(_) => {
            tracing::warn!(
                action = fields.id,
                "'arguments' must be a map, so it has no effect"
            );
            return Vec::new();
        }
    }
    match fields.term("arguments") {
        Some(Term::Record(arguments)) => arguments,
        _ => Vec::new(),
    }
}

/// The values of the arguments now.
pub(super) fn values(arguments: &[(String, Term)], call: &Call) -> Result<JsonMap> {
    let values = arguments
        .iter()
        .map(|(name, value)| Ok((name.clone(), value.value(&call.state)?.to_json())));
    values.collect()
}

fn failure(error: impl Into<Value>) -> Value {
    Record::new().with("error", error).into()
}

/// Only an error after which it is not safe to go on ends the run.
fn outcome(result: Result<serde_json::Value, ToolError>) -> Result<Outcome> {
    Ok(match result {
        Ok(value) => Ok(value.into()),
        Err(ToolError::Abort(error)) => return Err(error),
        Err(ToolError::Failed(error)) => Err(error.to_string()),
        Err(ToolError::InvalidArguments(error)) => Err(error.to_string()),
        Err(ToolError::Refused(text)) => Err(text),
        Err(ToolError::EndRun(contents)) => {
            let contents = contents.unwrap_or_default();
            Ok(Message::new(Role::TOOL, contents).text().into())
        }
        Err(ToolError::NeedsInput(_)) => {
            Err("The function needs a person first, and this action cannot ask for it".to_owned())
        }
        Err(_) => Err("The function gave no result".to_owned()),
    })
}

impl Action for CallTool {
    fn tool_state(&self) -> Vec<StateId> {
        let tools = self.name.choices(&self.tools);
        tools.into_iter().flat_map(Tool::state_ids).collect()
    }

    async fn run(&self, call: &mut Call) -> Result<Option<Step>> {
        let name = self.name.text(&call.state)?;
        if name.is_empty() {
            let id = &self.id;
            tracing::error!(action = %id, "The name of the function is empty");
            if let Some(path) = &self.result {
                let text = format!("Action '{id}': functionName expression evaluated to empty");
                call.state.set(path, failure(text))?;
            }
            return Ok(Some(Step::Done));
        }
        let arguments = values(&self.arguments, call)?;
        let is_marked = |tool: &Tool| tool.spec().needs_approval;
        if self.tools.get(&name).is_some_and(is_marked)
            || self.needs_approval.value(&call.state)?.is_truthy()
        {
            let forced = |tool: &Tool| tool.spec().forced_arguments.clone();
            let question = ToolApprovalRequest {
                forced_arguments: self.tools.get(&name).map_or_default(forced),
                request_id: Uuid::new_v4().to_string(),
                function_name: name,
                arguments,
            };
            let id = question.request_id.clone();
            call.ctx
                .ask_with_id::<_, ToolApprovalResponse>(&id, question);
            return Ok(None);
        }
        self.call(call, &name, arguments).await
    }
}

impl Asking<ToolApprovalRequest, ToolApprovalResponse> for CallTool {
    async fn resume(
        &self,
        call: &mut Call,
        question: ToolApprovalRequest,
        answer: ToolApprovalResponse,
    ) -> Result<Option<Step>> {
        let name = &question.function_name;
        if answer.approved {
            return self.call(call, name, question.arguments).await;
        }
        self.keep(call, answer.as_result(), answer.as_messages(name)?)?;
        Ok(Some(Step::Done))
    }
}

impl Asking<FunctionCallRequest, FunctionCallResponse> for CallTool {
    fn resume(
        &self,
        call: &mut Call,
        question: FunctionCallRequest,
        answer: FunctionCallResponse,
    ) -> impl Future<Output = Result<Option<Step>>> + Send {
        let outcome = match answer.error {
            Some(error) => Err(error),
            None => Ok(answer.result.into()),
        };
        let function = (&*question.function_name, &*question.request_id);
        let done = self.finish(call, function, &question.arguments, outcome);
        ready(done.map(|()| Some(Step::Done)))
    }
}
