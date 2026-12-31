//! The session of the framework, and the state that it comes from.

use agent_framework_core::Session;
use agent_framework_core::types::{JsonMap, Result};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::invalid;
use crate::state::{SessionState, is_digest};
use crate::time;

const WRONG: &str =
    "Committed migration session binding is invalid or does not match this destination entity.";

/// The id of the session: the one of the old entity when the state came from there. A service can know the conversation by it.
///
/// # Errors
///
/// The notes about the move are wrong, or they belong to another entity.
pub(super) fn source_id(state: &SessionState, own: &str) -> Result<String> {
    let Some(migration) = state.data().get("migration") else {
        return Ok(own.to_owned());
    };
    let wrong = || invalid(WRONG);
    let migration = migration.as_object().ok_or_else(wrong)?;
    let text = |name: &str| {
        let text = migration.get(name).and_then(Value::as_str);
        text.filter(|text| !text.trim().is_empty())
            .ok_or_else(wrong)
    };
    text("id")?;
    text("ownershipTransferId")?;
    for name in ["sourceDigest", "requestDigest"] {
        if !migration.get(name).is_some_and(is_digest) {
            return Err(wrong());
        }
    }
    time::read(text("createdAt")?).ok_or_else(wrong)?;
    for name in ["evidenceId", "completionEvidenceId"] {
        if migration.contains_key(name) {
            text(name)?;
        }
    }
    let source = text("sourceSessionId")?;
    if text("destinationSessionId")? != own || source == own {
        return Err(wrong());
    }
    if let Some(session) = state.session()
        && session.get("session_id").and_then(Value::as_str) != Some(source)
    {
        return Err(wrong());
    }
    Ok(source.to_owned())
}

/// The session for a turn, as the last turn left it.
///
/// # Errors
///
/// The saved session has a form that this program cannot read.
pub(super) fn restore(state: &SessionState, id: &str) -> Result<Session> {
    let Some(saved) = state
        .session()
        .filter(|saved| saved.contains_key("session_id"))
    else {
        return Ok(Session::with_id(id));
    };
    let mut known: JsonMap = ["service_session_id", "state"]
        .into_iter()
        .filter_map(|name| Some((name.to_owned(), saved.get(name)?.clone())))
        .collect();
    known.insert("type".to_owned(), json!("session"));
    known.insert("session_id".to_owned(), id.into());
    // The text of the error can have a part of the session.
    Session::deserialize(Value::Object(known))
        .map_err(|_| invalid("The saved session has a wrong form."))
}
