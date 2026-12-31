//! Around a tool call: `pre_tool_call` and `post_tool_call`.

use std::panic::{AssertUnwindSafe, resume_unwind};
use std::sync::Arc;

use agent_framework_core::telemetry::error_name;
use agent_framework_core::types::{Content, ErrorKind, JsonMap};
use agent_framework_core::{Middleware, MiddlewareFuture, Next, ToolCall, ToolError};
use futures_util::FutureExt as _;
use serde_json::Value;

use crate::block::{Refusal, refuse_tool, stop_after_failure};
use crate::run::Run;
use crate::settings::Bundle;
use crate::wire::{arguments_after, result_to_wire, write_result};

const BEFORE: &str = "pre_tool_call";
const AFTER: &str = "post_tool_call";

pub(crate) struct ToolSeam(pub(crate) Arc<Bundle>);

impl Middleware<ToolCall> for ToolSeam {
    fn handle<'a>(
        &'a self,
        call: &'a mut ToolCall,
        next: Next<'a, ToolCall>,
    ) -> MiddlewareFuture<'a, ToolCall> {
        Box::pin(async move {
            // The error ends the run: its kind says that it is not safe to go on.
            let run = Run::of(&call.context.values, &self.0, "function")?.clone();
            let mut shown = Shown::new(call);
            if let Err(refusal) = show_call(call, &run, &mut shown).await {
                call.output = Some(refuse_tool(refusal, BEFORE)?);
                return Ok(());
            }

            // A panic goes on to the tool loop, but the hooks see the end of the call first.
            let end = AssertUnwindSafe(next.run(call)).catch_unwind().await;
            let end = match end {
                Ok(end) => end,
                Err(panic) => {
                    show_failure(&run, shown, "Panic").await?;
                    resume_unwind(panic);
                }
            };
            match end {
                Ok(()) if asks_a_person(call.output.as_deref()) => Ok(()),
                Ok(()) => {
                    call.output = Some(show_result(call, &run, shown).await?);
                    Ok(())
                }
                Err(ToolError::EndRun(own)) => {
                    // A result that a middleware set wins over the one in the signal.
                    call.output = call.output.take().or(own);
                    if !asks_a_person(call.output.as_deref()) {
                        call.output = Some(show_result(call, &run, shown).await?);
                    }
                    Err(ToolError::EndRun(call.output.take()))
                }
                // The tool did not run yet. The hooks see the call again after the answer of the person.
                Err(ToolError::NeedsInput(contents)) => Err(ToolError::NeedsInput(contents)),
                Err(error) => {
                    if let Some(name) = name_of(&error) {
                        let failed = show_failure(&run, shown, &name).await;
                        failed.inspect_err(|_| call.output = None)?;
                    }
                    Err(error)
                }
            }
        })
    }
}

/// The call as the hooks know it, for both events.
struct Shown {
    id: String,
    name: String,
    arguments: JsonMap,
}

impl Shown {
    fn new(call: &ToolCall) -> Self {
        let id = &call.context.call_id;
        Self {
            // Some providers give no id. The two events must still belong together.
            id: if id.is_empty() {
                uuid::Uuid::new_v4().simple().to_string()
            } else {
                id.clone()
            },
            name: call.tool().name().to_owned(),
            arguments: call.arguments.clone(),
        }
    }
}

async fn show_call(call: &mut ToolCall, run: &Run, shown: &mut Shown) -> Result<(), Refusal> {
    let arguments = Value::Object(shown.arguments.clone());
    let changed = run
        .emit(|builder| builder.pre_tool_call(&shown.id, &shown.name, arguments))
        .await?;
    if let Some(changed) = changed {
        call.arguments = arguments_after(changed.after)?;
        shown.arguments.clone_from(&call.arguments);
    }
    Ok(())
}

/// The result that the model gets. After a no it is the reason, and nothing of the real result stays.
async fn show_result(
    call: &mut ToolCall,
    run: &Run,
    shown: Shown,
) -> Result<Vec<Content>, ToolError> {
    let output = call.output.take();
    let checked = check_result(output.as_deref(), run, shown).await;
    match checked {
        Ok(changed) => Ok(changed.or(output).unwrap_or_default()),
        Err(refusal) => {
            drop(call.context.result_properties.take());
            refuse_tool(refusal, AFTER)
        }
    }
}

async fn check_result(
    output: Option<&[Content]>,
    run: &Run,
    shown: Shown,
) -> Result<Option<Vec<Content>>, Refusal> {
    let value = result_to_wire(output);
    let arguments = Value::Object(shown.arguments);
    let event =
        run.emit(|builder| builder.post_tool_call(&shown.id, &shown.name, arguments, value, false));
    match event.await? {
        Some(changed) => Ok(Some(write_result(output, changed.after)?)),
        None => Ok(None),
    }
}

/// Shows that a call failed. The hooks get only the name of the error: its text can have a secret of the tool.
///
/// A no changes nothing, because there is no result that it could take away.
async fn show_failure(run: &Run, shown: Shown, name: &str) -> Result<(), ToolError> {
    let arguments = Value::Object(shown.arguments);
    let event = run.emit(|builder| {
        builder.post_tool_call(&shown.id, &shown.name, arguments, Value::from(name), true)
    });
    match event.await {
        Err(Refusal::Blocked(blocked)) => stop_after_failure(&blocked, AFTER),
        // A change of the name has no meaning.
        Ok(_) | Err(Refusal::Broken(_)) => Ok(()),
    }
}

/// The name of an error for the hooks; `None` when somebody stopped the run.
fn name_of(error: &ToolError) -> Option<String> {
    let name = match error {
        ToolError::Failed(error) | ToolError::Abort(error)
            if error.kind() == ErrorKind::Cancelled =>
        {
            return None;
        }
        ToolError::Failed(error) | ToolError::Abort(error) => error_name(error),
        ToolError::InvalidArguments(_) => "InvalidArguments".to_owned(),
        ToolError::Refused(_) => "Refused".to_owned(),
        _ => "ToolError".to_owned(),
    };
    Some(name)
}

/// True when the call waits for a person. Then there is no result yet.
fn asks_a_person(output: Option<&[Content]>) -> bool {
    matches!(output, Some([one]) if one.as_approval_request().is_some() || one.user_input_request)
}
