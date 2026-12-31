//! What a run gives when a hook says no, or when the hooks themselves fail.

use std::error::Error as StdError;

use agent_framework_core::types::{Content, Error, ErrorKind};
use agent_framework_core::{PartialRun, ToolError};
use agent_hooks::{InterceptionBlocked, InterceptionRecord};
use serde_json::{Value, json};

/// The longest reason or message of a hook that goes to a model or into an error.
const LONGEST_TEXT: usize = 1024;

/// The block that ended a run: which hook said no at which point, and why.
///
/// ```
/// # fn show(error: &agent_framework_core::types::Error) {
/// if let Some(block) = agent_framework_agent_hooks::blocked(error) {
///     let point = block.record.interception_point.as_str();
///     println!("blocked at {point}: {:?}", block.record.verdict.reason);
/// }
/// # }
/// ```
///
/// Only a decision of the hooks counts. A middleware can put an [`InterceptionBlocked`] of its own into an error, and this does not
/// find it.
#[must_use]
pub fn blocked(error: &Error) -> Option<&InterceptionBlocked> {
    let mut next: Option<&(dyn StdError + 'static)> = Some(error);
    while let Some(cause) = next {
        let known = cause.downcast_ref::<Error>();
        if let Some(FromHook(blocked)) = known.and_then(Error::detail) {
            return Some(blocked);
        }
        next = cause.source();
    }
    None
}

/// Marks an error of the hooks. Only this crate can make one.
struct FromHook(InterceptionBlocked);

/// Why an event did not let the work go on.
#[derive(Debug)]
pub(crate) enum Refusal {
    /// A hook said no, or a hook failed and the contract made a no of it.
    Blocked(Box<InterceptionBlocked>),
    /// The hooks said yes, but their change has no meaning here.
    Broken(Error),
}

impl From<InterceptionBlocked> for Refusal {
    fn from(blocked: InterceptionBlocked) -> Self {
        Self::Blocked(Box::new(blocked))
    }
}

impl From<Error> for Refusal {
    fn from(error: Error) -> Self {
        Self::Broken(error)
    }
}

impl From<Refusal> for Error {
    fn from(refusal: Refusal) -> Self {
        match refusal {
            Refusal::Blocked(blocked) => block_error(*blocked),
            Refusal::Broken(error) => error,
        }
    }
}

fn block_error(blocked: InterceptionBlocked) -> Error {
    let verdict = &blocked.record.verdict;
    let text = format!(
        "{} blocked: {} ({})",
        blocked.record.interception_point.as_str(),
        verdict.decision.as_str(),
        short(verdict.reason.as_deref().unwrap_or("no reason")),
    );
    let error = Error::new(ErrorKind::Middleware, text);
    error
        .with_source(blocked.clone())
        .with_detail(FromHook(blocked))
}

/// Marks an error of the tool hooks on its way through the tool loop. Only this crate can make one, so no other middleware can make its
/// error look like a decision of a hook.
struct FromToolHook(InterceptionBlocked);

/// The end of a tool call that a hook refused. The model reads the reason and goes on. When the hooks themselves failed, the run ends:
/// nobody would check the rest of it.
pub(crate) fn refuse_tool(refusal: Refusal, point: &str) -> Result<Vec<Content>, ToolError> {
    match refusal {
        Refusal::Blocked(blocked) => {
            stop_after_failure(&blocked, point)?;
            Ok(vec![Content::text(
                blocked_result(point, &blocked.record).to_string(),
            )])
        }
        Refusal::Broken(error) => {
            let failure = Error::new(ErrorKind::MiddlewareFailure, error.message());
            Err(ToolError::Abort(failure.with_source(error)))
        }
    }
}

/// Ends the run when the no comes from a failure of the hooks.
pub(crate) fn stop_after_failure(
    blocked: &InterceptionBlocked,
    point: &str,
) -> Result<(), ToolError> {
    let reason = blocked.record.verdict.reason.as_deref().unwrap_or_default();
    if !reason.starts_with("host_error:") {
        return Ok(());
    }
    let text = format!("agent-hooks {point} failed closed: {reason}");
    let error = Error::new(ErrorKind::MiddlewareFailure, text);
    Err(ToolError::Abort(
        error.with_detail(FromToolHook(blocked.clone())),
    ))
}

/// What the model reads in place of the result. It has nothing of the arguments or of the real result.
fn blocked_result(point: &str, record: &InterceptionRecord) -> Value {
    let reason = record.verdict.reason.as_deref().unwrap_or_default();
    let reason = if reason.is_empty() {
        "deny"
    } else {
        short(reason)
    };
    let mut result = json!({
        "error": format!("Tool call blocked by agent-hooks at {point}."),
        "reason": reason,
    });
    let message = record.verdict.message.as_deref().unwrap_or_default();
    if let (Value::Object(fields), false) = (&mut result, message.is_empty()) {
        fields.insert("message".to_owned(), Value::from(short(message)));
    }
    result
}

/// The error of a run as its caller sees it. A block of a tool hook looks like each other block. The caller gets no part of the answer,
/// because the hooks for the whole answer never saw it.
pub(crate) fn error_of_run(error: Error) -> Error {
    let known = error.detail::<PartialRun>().map(|partial| PartialRun {
        usage: partial.usage.clone(),
        model_calls: partial.model_calls,
        ..PartialRun::default()
    });
    let error = match error.detail::<FromToolHook>() {
        Some(FromToolHook(blocked)) => block_error(blocked.clone()),
        None => error,
    };
    match known {
        Some(known) => error.with_detail(known),
        None => error,
    }
}

/// Cuts a text of a hook. It goes into the next request to the model, so it must not grow without a limit.
fn short(text: &str) -> &str {
    text.get(..text.floor_char_boundary(LONGEST_TEXT))
        .unwrap_or(text)
}
