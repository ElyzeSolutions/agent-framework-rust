//! The value of an output in the form for a caller.

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_workflows::DataValue;
use serde_json::Value;

/// The types that can have a secret of the provider.
const ANSWERS: [&str; 4] = [
    "agent_response",
    "agent_response_update",
    "chat_response",
    "chat_response_update",
];
/// With the token somebody could go on with the work at the provider, and the state is only for this host.
const PRIVATE: [&str; 2] = ["continuation_token", "_operation_state"];

/// An output or a question of a workflow as JSON, without the private parts of an answer of an agent.
///
/// `allows` says whether the caller may see the link of a page for a consent.
///
/// # Errors
///
/// The value has no JSON form, or it has a link that nobody should open. The text of the error has no part of the value, so the caller
/// may read it.
pub fn public_output(data: &DataValue, allows: impl Fn(&str) -> bool) -> Result<Value> {
    let mut value = data.to_json().map_err(|_| {
        // The error can have a part of the value.
        let kind = data.data_type();
        let text = format!("Workflow output is not JSON-serializable: its type is {kind}.");
        Error::new(ErrorKind::Workflow, text)
    })?;
    // A value can be very deep, so this is no recursion.
    let mut open = vec![&mut value];
    while let Some(value) = open.pop() {
        match value {
            Value::Object(fields) => {
                let kind = fields.get("type").and_then(Value::as_str);
                if kind.is_some_and(|kind| ANSWERS.contains(&kind)) {
                    for name in PRIVATE {
                        fields.remove(name);
                    }
                } else if kind == Some("oauth_consent_request") {
                    let link = fields.get("consent_link").and_then(Value::as_str);
                    if !link.is_some_and(&allows) {
                        return Err(Error::new(
                            ErrorKind::Workflow,
                            "Workflow output contains an OAuth consent link outside the allowed origins.",
                        ));
                    }
                }
                open.extend(fields.values_mut());
            }
            Value::Array(items) => open.extend(items),
            _ => {}
        }
    }
    Ok(value)
}
