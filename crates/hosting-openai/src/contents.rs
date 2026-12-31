//! Contents that each API shows in the same form.

use agent_framework_core::types::{Content, ContentKind};

/// The text of a failure in the answer.
pub(crate) fn error_text(content: &Content) -> Option<String> {
    let ContentKind::Error(error) = &content.kind else {
        return None;
    };
    let message = error.message.as_deref().filter(|text| !text.is_empty());
    let message = message.unwrap_or("Unknown error");
    let code = error.error_code.as_deref().filter(|code| !code.is_empty());
    Some(match code {
        Some(code) => format!("Error {code}: {message}"),
        None => message.to_owned(),
    })
}
