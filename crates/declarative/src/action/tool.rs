//! `InvokeFunctionTool`: runs a tool of the program, with or without a question to a person before.

use std::collections::BTreeMap;
use std::sync::Arc;

use agent_framework_core::types::{Content, JsonMap, Message, Result, Role};
use agent_framework_core::{Tool, ToolContext, ToolError};
use agent_framework_workflows::{DataType, WorkflowData};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::agent::auto_send;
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
}

/// What a tool gave, or why it gave nothing.
type Outcome = Result<Value, String>;

impl CallTool {
    /// Reads `functionName`, `arguments`, `requireApproval`, and `output` with `result`, `messages` and `autoSend`.
    pub(super) fn read(fields: Fields<'_>, services: &Services) -> Result<Self> {
        let output = fields.inner("output");
        let read = |name| match output {
            Some(output) => output.short_variable(name),
            None => Ok(None),
        };
        Ok(Self {
            id: fields.id.to_owned(),
            tools: Arc::clone(&services.tools),
            name: fields.term_or_blank("functionName")?,
            arguments: arguments(fields)?,
            needs_approval: fields.term_or_blank("requireApproval")?,
            messages: read("messages")?,
            result: read("result")?,
            auto_send: auto_send(output)?,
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

    /// Runs the tool. Its failure is a value of the workflow, not an error of the run.
    async fn call(&self, call: &mut Call, name: &str, arguments: JsonMap) -> Result<()> {
        // A mistake in the formula must show before the tool does anything.
        let is_shown = self.auto_send.value(&call.state)?.is_truthy();
        let call_id = Uuid::new_v4().to_string();
        let shown = serde_json::to_string(&arguments)?;
        let outcome = match self.tools.get(name) {
            Some(tool) => {
                let context = ToolContext {
                    values: call.ctx.values()?,
                    id: call_id.clone(),
                    call_id: call_id.clone(),
                    ..ToolContext::default()
                };
                outcome(tool.invoke_raw(arguments, context).await)?
            }
            None => Err(format!("Function '{name}' not found in registry")),
        };
        let value = match outcome {
            Ok(value) => value,
            Err(error) => {
                // The error can hold data of the user, so the log has only the names.
                tracing::error!(action = %self.id, function = name, "The function gave no result");
                return self.keep(call, failure(error), Value::Table(Vec::new()));
            }
        };
        let text = value.to_text().into_owned();
        let asked = Message::new(
            Role::ASSISTANT,
            vec![Content::function_call(call_id.as_str(), name, shown)],
        );
        let answered = Message::new(
            Role::TOOL,
            vec![Content::function_result(call_id, text.as_str())],
        );
        let messages = vec![message::to_value(&asked)?, message::to_value(&answered)?];
        if is_shown && !value.is_blank() {
            call.ctx.output(text);
        }
        self.keep(call, value, Value::Table(messages))
    }
}

/// The arguments of a tool. A value that is no map gives none, as in Python.
pub(super) fn arguments(fields: Fields<'_>) -> Result<Vec<(String, Term)>> {
    match fields.get("arguments") {
        None => return Ok(Vec::new()),
        Some(Value::Record(_)) => {}
        Some(_) => {
            tracing::warn!(
                action = fields.id,
                "'arguments' must be a map, so it has no effect"
            );
            return Ok(Vec::new());
        }
    }
    Ok(match fields.term("arguments")? {
        Some(Term::Record(arguments)) => arguments,
        _ => Vec::new(),
    })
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
            let question = ToolApprovalRequest {
                request_id: Uuid::new_v4().to_string(),
                function_name: name,
                arguments,
            };
            let id = question.request_id.clone();
            call.ctx
                .ask_with_id::<_, ToolApprovalResponse>(&id, question);
            return Ok(None);
        }
        self.call(call, &name, arguments).await?;
        Ok(Some(Step::Done))
    }
}

impl Asking for CallTool {
    type Question = ToolApprovalRequest;
    type Answer = ToolApprovalResponse;

    async fn resume(
        &self,
        call: &mut Call,
        question: ToolApprovalRequest,
        answer: ToolApprovalResponse,
    ) -> Result<Option<Step>> {
        let name = &question.function_name;
        if answer.approved {
            self.call(call, name, question.arguments).await?;
        } else {
            self.keep(call, answer.as_result(), answer.as_messages(name)?)?;
        }
        Ok(Some(Step::Done))
    }
}
