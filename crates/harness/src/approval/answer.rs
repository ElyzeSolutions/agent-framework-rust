//! An answer to an approval request that is also valid for later calls.

use agent_framework_core::types::{Content, JsonMap, Result};
use serde_json::{Value, json};

use super::ApprovalScope;

/// Where an answer says that it is valid for later calls.
const PROPERTY: &str = "tool_approval";
const SCOPE: &str = "always_approve";
const TOOL: &str = "tool";
const TOOL_WITH_ARGUMENTS: &str = "tool_with_arguments";

/// Says yes to this request and to all later calls of the same tool in the session.
///
/// Only a [`ToolApproval`](super::ToolApproval) understands the second part. The reason is a note for the program.
///
/// # Errors
///
/// The content is not an approval request.
pub fn always_approve_tool(request: &Content, reason: Option<&str>) -> Result<Content> {
    answer(request, TOOL, reason)
}

/// Says yes to this request and to all later calls of the same tool with the same arguments in the session.
///
/// # Errors
///
/// The content is not an approval request.
pub fn always_approve_tool_with_arguments(
    request: &Content,
    reason: Option<&str>,
) -> Result<Content> {
    answer(request, TOOL_WITH_ARGUMENTS, reason)
}

fn answer(request: &Content, scope: &str, reason: Option<&str>) -> Result<Content> {
    let mut answer = request.to_approval_response(true)?;
    let mut about = JsonMap::from_iter([(SCOPE.to_owned(), json!(scope))]);
    if let Some(reason) = reason {
        about.insert("reason".to_owned(), json!(reason));
    }
    answer
        .additional_properties
        .insert(PROPERTY.to_owned(), Value::Object(about));
    Ok(answer)
}

/// Takes the scope out of an answer, so no later layer and no saved message has it.
pub(super) fn take_scope(answer: &mut Content) -> Option<ApprovalScope> {
    let about = answer.additional_properties.remove(PROPERTY)?;
    match about.get(SCOPE)?.as_str()? {
        TOOL => Some(ApprovalScope::Tool),
        TOOL_WITH_ARGUMENTS => Some(ApprovalScope::ToolWithArguments),
        _ => None,
    }
}

/// Removes a scope that the service of the model wrote into its request. Else a plain yes would copy it and count for all later calls.
pub(super) fn without_scope(request: &mut Content) {
    request.additional_properties.remove(PROPERTY);
}
