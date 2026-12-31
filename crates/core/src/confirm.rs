//! When the calls of an answer may run.
//!
//! A model writes a call before its provider knows how the answer ends. A filter can still take the answer back, a limit can cut it,
//! and a line can break. So each client confirms the calls at the end of an answer, before the caller gets the complete answer.

use agent_framework_types::{
    ChatResponse, Content, ContentKind, Error, ErrorKind, FinishReason, Result,
};

/// How much of an unknown reason an error shows. The reason is a text of the service.
const LONGEST_REASON: usize = 40;

/// True for a call that this program must run: the service did not run it, and it is not only there for information.
#[must_use]
pub fn is_local_call(content: &Content) -> bool {
    match &content.kind {
        ContentKind::FunctionCall(call) => !call.informational_only && !call.hosted,
        ContentKind::ComputerCall(call) => !call.informational_only,
        _ => false,
    }
}

/// Gives an answer back when its calls may run. An answer without a call for this program is always good.
///
/// `is_complete` is explained at [`confirm_end`].
///
/// # Errors
///
/// The answer has such a call, and [`confirm_end`] refuses its end.
pub fn confirm_answer(response: ChatResponse, is_complete: bool) -> Result<ChatResponse> {
    let mut contents = response.messages.iter().flat_map(|it| &it.contents);
    if contents.any(is_local_call) {
        confirm_end(response.finish_reason.as_ref(), is_complete)?;
    }
    Ok(response)
}

/// Checks the end of an answer that has a call for this program.
///
/// Only [`FinishReason::TOOL_CALLS`] and [`FinishReason::STOP`] confirm it. Many services say `stop` also when the model calls a tool.
/// A limit, a filter, a refusal and a reason that nobody knows do not confirm it.
///
/// Some services give no reason. Then `is_complete` decides: the answer came as a whole body, or its stream had the mark that the
/// service sends after the last event. A stream that only stopped was cut, and it is not complete.
///
/// # Errors
///
/// The end does not confirm the call. The kind is [`ErrorKind::ResponseInvalidated`], so the tool loop runs nothing and goes back to
/// the state before the request. The reason, when there is one, is a detail of the error.
pub fn confirm_end(reason: Option<&FinishReason>, is_complete: bool) -> Result<()> {
    let start = "The provider did not confirm the end of the answer";
    let rule = "local function calls in it must not execute.";
    let Some(reason) = reason else {
        if is_complete {
            return Ok(());
        }
        let text = format!("{start}: it has no finish reason; {rule}");
        return Err(Error::new(ErrorKind::ResponseInvalidated, text));
    };
    if [FinishReason::TOOL_CALLS, FinishReason::STOP].contains(reason) {
        return Ok(());
    }
    let shown: String = reason.as_str().chars().take(LONGEST_REASON).collect();
    let text = format!("{start}: its finish reason is {shown:?}; {rule}");
    Err(Error::new(ErrorKind::ResponseInvalidated, text).with_detail(reason.clone()))
}
