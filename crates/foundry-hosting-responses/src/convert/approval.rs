//! Which question of the agent a stored item means.

use agent_framework_core::Session;
use agent_framework_core::types::{Content, JsonMap};
use serde_json::{Value, json};

use super::same_json::is_same_json;
use super::{needed, text};
use crate::clean::PRIVATE;
use crate::failure::{Failure, Result};
use crate::output::{APPROVAL_ID, APPROVAL_SESSION, server_label, text::arguments_text};

/// Before the id and the occurrence of a question on its item.
const FORM: &str = "agent-framework-approval-v1:";

/// The id and the occurrence of a question as one text. The occurrence is new each time the agent asks, so an old item never fits a new
/// question with the same id.
pub(crate) fn encode_approval_id(id: &str, occurrence: &str) -> String {
    format!("{FORM}{}", json!([id, occurrence]))
}

fn old_form() -> Failure {
    Failure::prompt("The approval uses an unsupported stored format; start a new conversation.")
}

fn wrong_question() -> Failure {
    Failure::prompt("The stored approval does not match the current native pending request.")
}

/// Compares the item of a question with the open question of the session, and gives the id of the agent. The item comes from the store,
/// never from the caller.
pub(crate) fn approval_id(
    item: &JsonMap,
    session: &Session,
    open: impl FnOnce(&str) -> Option<(Content, String)>,
) -> Result<String> {
    let notes = item.get(PRIVATE).and_then(Value::as_object);
    let note = |key: &str| notes.and_then(|notes| text(notes, key));
    let saved = note(APPROVAL_ID).filter(|id| !id.is_empty());
    let saved = saved.ok_or_else(old_form)?;
    if note(APPROVAL_SESSION) != Some(session.id()) {
        let text = "The approval does not belong to this native session.";
        return Err(Failure::prompt(text));
    }
    let saved = saved.strip_prefix(FORM).ok_or_else(old_form)?;
    let ids: (String, String) = serde_json::from_str(saved).map_err(|_| old_form())?;
    let (id, occurrence) = ids;
    if id.is_empty() || occurrence.is_empty() {
        return Err(old_form());
    }
    let (request, now) = open(&id).ok_or_else(wrong_question)?;
    // The item has the call as the person saw it.
    let shown = request.shown_call();
    let call = shown.as_deref().and_then(Content::as_function_call);
    let call = call.ok_or_else(wrong_question)?;
    let is_same = now == occurrence
        && text(item, "server_label") == Some(server_label(call.server_name.as_deref()))
        && text(item, "name") == Some(call.name.as_str())
        && text(item, "arguments")
            .is_some_and(|saved| is_same_json(saved, &arguments_text(call.arguments.as_ref())));
    if is_same {
        Ok(id)
    } else {
        Err(wrong_question())
    }
}

/// A page where a person gives a consent.
pub(super) fn consent(item: &JsonMap) -> Result<Content> {
    let content = Content::consent_request(needed(item, "consent_link")?);
    Ok(
        match text(item, "server_label").filter(|label| !label.is_empty()) {
            Some(label) => content
                .with_property("openai", json!({"server_label": label}))
                .with_property("server_label", label),
            None => content,
        },
    )
}
