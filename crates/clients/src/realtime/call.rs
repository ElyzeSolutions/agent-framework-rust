//! One call: the middleware, the check of the arguments, the tool, and the result for the model.

use std::panic::AssertUnwindSafe;
use std::sync::Arc;

use agent_framework_core::types::{Content, Error, FunctionCall, FunctionResult};
use agent_framework_core::{
    Endpoint, MiddlewareFuture, Next, RunControl, Tool, ToolCall, ToolContext, ToolError,
};
use futures_util::FutureExt as _;

use super::session::Shared;

// The model knows these texts from the runs of an agent.
const FAILED: &str = "Error: Function failed.";
const BAD_ARGUMENTS: &str = "Error: Argument parsing failed.";
const NO_PLACE: &str = "The tool did not run: this run has no tool calls left. Do not call it again. Answer with what you have.";

/// How a call ended.
pub(super) enum End {
    /// The model gets this result.
    Result(Content),
    /// The model gets this result, and the tool failed.
    Failed(Content),
    /// The tool needs a person.
    Question(Vec<Content>),
    /// The program gets the word. The model gets the result, when there is one.
    Over(Option<Content>),
    /// It is not safe to go on.
    Abort(Error),
}

/// The innermost step: it checks the arguments, that a middleware can have changed, and runs the tool.
struct Body;

impl Endpoint<ToolCall> for Body {
    fn call<'a>(&'a self, call: &'a mut ToolCall) -> MiddlewareFuture<'a, ToolCall> {
        Box::pin(async move {
            let arguments = call.arguments.clone();
            call.arguments = call.tool().check_arguments(arguments)?;
            let arguments = call.arguments.clone();
            let work = call.tool().run(arguments, call.context.clone());
            call.output = Some(work.await?);
            Ok(())
        })
    }
}

/// Runs a call. The control says afterwards whether the tool asked for the answer.
pub(super) async fn run(
    shared: Arc<Shared>,
    call: FunctionCall,
    tool: Tool,
    control: RunControl,
) -> End {
    let info = &shared.call;
    let context = ToolContext {
        values: info.values.clone(),
        run_id: Arc::clone(&info.run_id),
        id: call.id.clone().unwrap_or_else(|| call.call_id.clone()),
        call_id: call.call_id.clone(),
        control,
        stop: info.stop.clone(),
        deadline: info.deadline,
        ..ToolContext::default()
    };
    let properties = context.result_properties.clone();
    let mut state = ToolCall::new(tool, call.arguments_map(), context);
    let next = Next::new(&shared.rules.middleware, &Body);
    // A tool that panics is a tool that failed. The session goes on.
    let end = AssertUnwindSafe(next.run(&mut state)).catch_unwind().await;
    let end = end.unwrap_or_else(|_| Err(ToolError::message("The tool panicked.")));
    let ended = finish(&shared, &call, state.output.take(), end);
    if matches!(ended, End::Failed(_)) {
        // The text of the error can be private.
        tracing::warn!(
            tool = state.tool().name(),
            "A tool of a live session failed."
        );
    }
    match ended {
        End::Result(mut result) => {
            result.additional_properties.extend(properties.take());
            End::Result(result)
        }
        other => other,
    }
}

fn finish(
    shared: &Shared,
    call: &FunctionCall,
    output: Option<Vec<Content>>,
    end: Result<(), ToolError>,
) -> End {
    let shown = |text: &str, detail: String| {
        let text = if shared.rules.shows_errors {
            format!("{text} Exception: {detail}")
        } else {
            text.to_owned()
        };
        End::Failed(error(call, text, detail))
    };
    match end {
        Ok(()) => {
            let contents = output.unwrap_or_default();
            if contents.iter().any(is_question) {
                return End::Question(contents);
            }
            End::Result(result(call, contents))
        }
        Err(ToolError::EndRun(own)) => End::Over(output.or(own).map(|items| result(call, items))),
        Err(ToolError::NeedsInput(contents)) => End::Question(contents),
        Err(ToolError::Abort(error)) => End::Abort(error),
        Err(ToolError::Refused(reason)) => End::Result(result(call, vec![Content::text(reason)])),
        Err(ToolError::InvalidArguments(problem)) => shown(BAD_ARGUMENTS, problem.detail),
        Err(ToolError::Failed(error)) => shown(FAILED, error.to_string()),
        Err(_) => shown(FAILED, "The tool ended in an unknown way.".to_owned()),
    }
}

/// A middleware can ask a person in the place of the tool.
fn is_question(content: &Content) -> bool {
    content.user_input_request || content.as_approval_request().is_some()
}

/// The result of a call with a name that no tool has.
pub(super) fn unknown(call: &FunctionCall) -> Content {
    let name = &call.name;
    let text = format!("Error: Requested function \"{name}\" not found.");
    error(call, text, format!("'Function \"{name}\" not found.'"))
}

/// The result of a call after a limit. No tool failed.
pub(super) fn no_place(call: &FunctionCall) -> Content {
    result(call, vec![Content::text(NO_PLACE)])
}

fn error(call: &FunctionCall, text: String, exception: String) -> Content {
    let mut content = result(call, vec![Content::text(text)]);
    if let Some(result) = content.as_function_result_mut() {
        result.exception = Some(exception);
    }
    content
}

fn result(call: &FunctionCall, items: Vec<Content>) -> Content {
    let mut content = Content::function_result(call.call_id.as_str(), "");
    if let Some(result) = content.as_function_result_mut() {
        *result = FunctionResult::new(call.call_id.as_str(), items);
    }
    content
}
