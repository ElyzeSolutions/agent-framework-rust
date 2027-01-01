//! The results that the loop makes, with their fixed texts. The model reads them, and programs compare them.

use agent_framework_core::telemetry::error_name;
use agent_framework_core::types::{Content, ContentKind};
use agent_framework_core::{ArgumentError, ToolError};

use crate::LoopConfig;
use crate::contents::{mark_question, name_of};

const FAILED: &str = "Error: Function failed.";
const BAD_ARGUMENTS: &str = "Error: Argument parsing failed.";
const CONSENT: &str = "Error: OAuth consent is required. This tool invocation did not complete. The user must authorize access before this tool can be invoked in a later request.";
const NO_REQUEST: &str = "Tool requires user input but no request details were provided.";
const TWO_RESULTS: &str =
    "An OAuth consent interruption must contain at most one terminal function result.";
/// The result of a call that got no place under an exact limit.
const NO_PLACE: &str = "The tool did not run: this run has no tool calls left. Do not call it again. Answer with what you have.";
const ABORTED: &str =
    "Error: Tool execution was aborted by middleware before a result was produced.";
const ABORTED_BEFORE: &str = "Error: Tool execution was aborted before a result was produced.";
const UNCERTAIN: &str = "Error: The tool was stopped while it worked. It is not known whether the tool had an effect. Check the state before you call it again.";
const NOT_STARTED: &str =
    "Error: The run was stopped before the tool started. The tool did not run.";
const REJECTED: &str = "Error: Tool call invocation was rejected by user.";
/// The mark on the result of a refused call.
const REJECTION: &str = "_approval_rejection_result";

/// Why a call of a batch has no result of its own.
#[derive(Clone, Copy)]
pub(crate) enum NoResult<'a> {
    /// A middleware stopped the batch.
    Aborted,
    /// A call of the batch has this unknown name.
    Unknown(&'a str),
    /// Somebody stopped the run before the call started.
    NotStarted,
    /// The tool was stopped while it worked, by a stop of the run or by another call of its batch.
    Uncertain,
}

/// A normal result with these parts.
pub(crate) fn of(call: &Content, items: Vec<Content>) -> Content {
    let body = call.as_function_call();
    let call_id = body.map_or("", |body| body.call_id.as_str());
    let mut content = Content::function_result(call_id, "");
    if let Some(result) = content.as_function_result_mut() {
        *result = agent_framework_core::types::FunctionResult::new(call_id, items);
        result.id = body.and_then(|body| body.id.clone());
    }
    content
        .additional_properties
        .clone_from(&call.additional_properties);
    content
}

/// A result that is only a text.
pub(crate) fn text(call: &Content, text: impl Into<String>) -> Content {
    of(call, vec![Content::text(text)])
}

/// An error result. `exception` is for the program. It never goes into JSON.
pub(crate) fn error(
    call: &Content,
    text: impl Into<String>,
    exception: impl Into<String>,
) -> Content {
    let mut content = self::text(call, text);
    if let Some(result) = content.as_function_result_mut() {
        result.exception = Some(exception.into());
    }
    content
}

/// The text about a name that no tool has.
pub(crate) fn not_found(name: &str) -> String {
    format!("Error: Requested function \"{name}\" not found.")
}

/// The result of a call with an unknown name. In Python it has no framework id, and then it can close another call with the same
/// `call_id`.
pub(crate) fn unknown(call: &Content) -> Content {
    let name = name_of(call);
    let exception = format!("'Function \"{name}\" not found.'");
    error(call, not_found(name), exception)
}

/// The result of a call that a person refused. No tool failed.
pub(crate) fn rejected(call: &Content) -> Content {
    let mut content = text(call, REJECTED);
    let mark = serde_json::Value::Bool(true);
    content
        .additional_properties
        .insert(REJECTION.to_owned(), mark);
    content
}

/// The result of a call that waited, when the tools are off now. `what` says why it waited.
pub(crate) fn limited(call: &Content, what: &str) -> Content {
    let text =
        format!("Error: Function invocation limit reached before the {what} tool could run.");
    error(call, text, "FunctionInvocationLimit")
}

/// The result of a call that got no place. It is not an error: no tool failed.
pub(crate) fn no_place(call: &Content) -> Content {
    text(call, NO_PLACE)
}

/// The result of a tool that failed. The log gets one warning.
pub(crate) fn failed(call: &Content, end: &ToolError, config: &LoopConfig) -> Content {
    let kind = match end {
        ToolError::Failed(error) | ToolError::Abort(error) => error_name(error),
        _ => "Tool".to_owned(),
    };
    failed_with(call, &kind, &text_of(end), config)
}

fn failed_with(call: &Content, kind: &str, exception: &str, config: &LoopConfig) -> Content {
    warn(call, kind, exception, config);
    error(call, with_detail(FAILED, exception, config), exception)
}

/// The result of a call with wrong arguments.
pub(crate) fn bad_arguments(
    call: &Content,
    problem: &ArgumentError,
    config: &LoopConfig,
) -> Content {
    warn(call, "InvalidArguments", &problem.detail, config);
    let text = with_detail(BAD_ARGUMENTS, &problem.detail, config);
    error(call, text, problem.detail.as_str())
}

/// The result of a call that the model client could not read.
pub(crate) fn unreadable(call: &Content, problem: &str, config: &LoopConfig) -> Content {
    warn(call, "InvalidArguments", problem, config);
    error(call, with_detail(BAD_ARGUMENTS, problem, config), problem)
}

/// The parts that a tool gives when it needs a person. A consent always comes with one result, so that the service has an answer.
pub(crate) fn needs_input(
    call: &Content,
    mut contents: Vec<Content>,
    config: &LoopConfig,
) -> Vec<Content> {
    let is_result = |content: &&Content| content.as_function_result().is_some();
    let is_consent = |content: &Content| matches!(content.kind, ContentKind::ConsentRequest(_));
    if contents.iter().any(is_consent) {
        match contents.iter().filter(is_result).count() {
            0 => contents.insert(0, error(call, CONSENT, "OAuthConsentRequired")),
            1 => {}
            _ => return vec![failed_with(call, "Tool", TWO_RESULTS, config)],
        }
    }
    if contents.is_empty() {
        return vec![error(call, NO_REQUEST, "UserInputRequiredException")];
    }
    for content in &mut contents {
        adopt(content, call);
    }
    contents
}

/// Gives a part of a tool the ids of the call, so that the answer of a person finds its call.
pub(crate) fn adopt(content: &mut Content, call: &Content) {
    let Some(call) = call.as_function_call() else {
        return;
    };
    let id = call.id.clone().unwrap_or_else(|| call.call_id.clone());
    match &mut content.kind {
        ContentKind::FunctionResult(result) => {
            result.call_id.clone_from(&call.call_id);
            result.id = Some(id);
        }
        ContentKind::FunctionCall(inner) => {
            inner.call_id.clone_from(&call.call_id);
            inner.id.get_or_insert(id);
        }
        ContentKind::ComputerCall(inner) => {
            inner.call_id.clone_from(&call.call_id);
            if inner.id.is_empty() {
                inner.id = id;
            }
        }
        ContentKind::ApprovalRequest(request) if request.id.is_empty() => request.id = id,
        ContentKind::ApprovalRequest(_) => {}
        _ if content.user_input_request => mark_question(content, &call.call_id, &id),
        _ => {}
    }
}

/// The result for a call that a stopped batch left without one.
pub(crate) fn none(call: &Content, reason: NoResult<'_>) -> Content {
    match reason {
        NoResult::Aborted => error(call, ABORTED, "MiddlewareFailure"),
        NoResult::Unknown(message) => {
            error(call, format!("{ABORTED_BEFORE} {message}"), "KeyError")
        }
        NoResult::NotStarted => error(call, NOT_STARTED, "Cancelled"),
        NoResult::Uncertain => error(call, UNCERTAIN, "Cancelled"),
    }
}

/// The text of an error of a tool, for the program.
pub(crate) fn text_of(error: &ToolError) -> String {
    match error {
        ToolError::Failed(error) | ToolError::Abort(error) => error.to_string(),
        ToolError::InvalidArguments(problem) => problem.detail.clone(),
        ToolError::Refused(reason) => reason.clone(),
        _ => String::new(),
    }
}

fn with_detail(text: &str, detail: &str, config: &LoopConfig) -> String {
    if config.shows_errors_to_model {
        format!("{text} Exception: {detail}")
    } else {
        text.to_owned()
    }
}

fn warn(call: &Content, kind: &str, exception: &str, config: &LoopConfig) {
    let hint = if config.shows_errors_to_model {
        ""
    } else {
        " Set `shows_errors_to_model` for the full detail."
    };
    let name = name_of(call);
    let text = format!(
        "Function '{name}' raised an exception; returning an error result to the model.{hint}"
    );
    let exception = config.logs_private_data.then_some(exception);
    // Safe in a log: `text` has only the name of the tool, and `exception` is here only when the program allows it.
    tracing::warn!(error.type = kind, exception, "{text}");
}
