//! The records of finished turns.

use std::time::Duration;

use agent_framework_core::types::{
    AgentResponse, Content, ContentKind, ErrorContent, JsonMap, Message, Result, Role,
};
use chrono::{DateTime, Utc};
use serde_json::Value;

use super::check::{Instant, check_identifier, check_state, check_transition};
use super::entry::has_error_content;
use super::failure::{errors, errors_mut, terminal_error};
use super::shared::StoredResponse;
use super::{SCHEMA, data, data_mut};
use crate::{invalid, time};

const EXPIRED: &str = "response_expired";
const EXPIRED_TEXT: &str = "This request completed, but its response delivery window has expired.";

/// How a finished turn ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The agent answered. A failed tool does not change that.
    Succeeded,
    /// The turn failed.
    Failed,
}

impl Outcome {
    /// The word in the saved state.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
        }
    }

    fn read(value: Option<&Value>) -> Option<Self> {
        match value?.as_str()? {
            "succeeded" => Some(Self::Succeeded),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

/// The status that the framework writes into the properties of an answer.
fn status(properties: &JsonMap) -> Option<&str> {
    properties.get("durable_status").and_then(Value::as_str)
}

fn is_expired(error: &ErrorContent) -> bool {
    error.error_code.as_deref() == Some(EXPIRED)
}

/// How the turn of an answer ended. `None`: the answer is only a message about a turn, for example "accepted".
pub(crate) fn outcome_of(response: &AgentResponse) -> Option<Outcome> {
    let properties = &response.additional_properties;
    match status(properties) {
        Some("accepted") => return None,
        Some("already_completed") => return Outcome::read(properties.get("durable_outcome")),
        _ if errors(response).any(is_expired) => {
            return Outcome::read(properties.get("durable_outcome"));
        }
        Some("error") => return Some(Outcome::Failed),
        _ => {}
    }
    Some(match errors(response).next() {
        Some(_) => Outcome::Failed,
        None => Outcome::Succeeded,
    })
}

/// Checks a whole state of the version that this program writes.
pub(super) fn check(state: &JsonMap) -> Result<()> {
    check_state(state)?;
    if state
        .get("schemaVersion")
        .is_none_or(|version| version != SCHEMA)
    {
        return Err(invalid(format!(
            "Delivery state requires schemaVersion {SCHEMA}."
        )));
    }
    for result in part(state, "terminalResults")
        .into_iter()
        .flat_map(JsonMap::values)
    {
        let response = result.get("response").and_then(Value::as_object);
        let has_error = response.is_some_and(|response| {
            let properties = response.get("extensionData").and_then(Value::as_object);
            properties.and_then(status) == Some("error") || has_error_content(response)
        });
        if has_error && Outcome::read(result.get("outcome")) == Some(Outcome::Succeeded) {
            return Err(conflict());
        }
    }
    Ok(())
}

fn conflict() -> agent_framework_core::types::Error {
    invalid("A succeeded terminal result conflicts with its response failure evidence.")
}

fn part<'a>(state: &'a JsonMap, name: &str) -> Option<&'a JsonMap> {
    data(state).get(name).and_then(Value::as_object)
}

fn part_mut<'a>(state: &'a mut JsonMap, name: &str) -> Result<&'a mut JsonMap> {
    (data_mut(state)?
        .get_mut(name)
        .and_then(Value::as_object_mut))
    .ok_or_else(|| invalid(format!("{name} must be a JSON object.")))
}

fn receipt<'a>(state: &'a JsonMap, id: &str) -> Option<&'a Value> {
    part(state, "completionReceipts")?.get(id)
}

pub(super) fn outcome(state: &JsonMap, id: &str) -> Option<Outcome> {
    Outcome::read(receipt(state, id)?.get("outcome"))
}

pub(super) fn result(state: &JsonMap, id: &str) -> Result<Option<StoredResponse>> {
    let result = part(state, "terminalResults").and_then(|results| results.get(id));
    let response = result
        .and_then(|result| result.get("response"))
        .and_then(Value::as_object);
    response.cloned().map(StoredResponse::from_json).transpose()
}

pub(super) fn record(
    state: &mut JsonMap,
    id: &str,
    response: &StoredResponse,
    window: Duration,
    now: DateTime<Utc>,
) -> Result<bool> {
    check_identifier(&id.into(), "correlation_id")?;
    if receipt(state, id).is_some() {
        return Ok(false);
    }
    let end = time::after(now, window).filter(|end| *end > now);
    let end =
        end.ok_or_else(|| invalid("The delivery window must be positive and not too long."))?;
    let answer = response.response()?;
    let is_message = matches!(
        status(&answer.additional_properties),
        Some("accepted" | "already_completed")
    ) || errors(&answer).any(is_expired);
    let outcome = outcome_of(&answer).filter(|_| !is_message).ok_or_else(|| {
        invalid("A new completion requires a known invocation outcome, not an acknowledgement.")
    })?;

    let mut receipt = JsonMap::from_iter([
        ("correlationId".to_owned(), id.into()),
        ("outcome".to_owned(), outcome.as_str().into()),
        ("completedAt".to_owned(), time::write(now).into()),
        ("resultExpiresAt".to_owned(), time::write(end).into()),
    ]);
    let mut result = receipt.clone();
    result.insert("response".to_owned(), response.json().clone().into());
    if outcome == Outcome::Failed {
        result.insert("error".to_owned(), terminal_error(&answer));
    }
    receipt.insert("resultState".to_owned(), "available".into());

    let mut new = state.clone();
    part_mut(&mut new, "terminalResults")?.insert(id.to_owned(), result.into());
    part_mut(&mut new, "completionReceipts")?.insert(id.to_owned(), receipt.into());
    commit(state, new, now)?;
    Ok(true)
}

/// Replaces the state when the new one is valid and keeps all finished turns.
fn commit(state: &mut JsonMap, new: JsonMap, now: DateTime<Utc>) -> Result<()> {
    check(&new)?;
    check_transition(state, &new, now)?;
    *state = new;
    Ok(())
}

pub(super) fn expire(state: &mut JsonMap, now: DateTime<Utc>) -> Result<usize> {
    let clock = Instant::of(now);
    let mut over = Vec::new();
    for (id, result) in part(state, "terminalResults").into_iter().flatten() {
        if let Some(end) = result.get("resultExpiresAt")
            && Instant::read(end, "resultExpiresAt")? <= clock
        {
            over.push(id.clone());
        }
    }
    if over.is_empty() {
        return Ok(0);
    }
    let mut new = state.clone();
    let results = part_mut(&mut new, "terminalResults")?;
    for id in &over {
        results.remove(id);
    }
    let receipts = part_mut(&mut new, "completionReceipts")?;
    for id in &over {
        if let Some(receipt) = receipts.get_mut(id).and_then(Value::as_object_mut) {
            receipt.insert("resultState".to_owned(), "unavailable".into());
            receipt.insert("resultUnavailableAt".to_owned(), time::write(now).into());
        }
    }
    commit(state, new, now)?;
    Ok(over.len())
}

/// Removes the proofs of these turns.
pub(super) fn remove_receipts<'a>(
    state: &mut JsonMap,
    ids: impl Iterator<Item = &'a str>,
) -> Result<()> {
    let receipts = part_mut(state, "completionReceipts")?;
    for id in ids {
        receipts.remove(id);
    }
    Ok(())
}

/// The next time when an answer can go.
pub(super) fn next_end(state: &JsonMap, now: DateTime<Utc>) -> Result<Option<DateTime<Utc>>> {
    let clock = Instant::of(now);
    let mut next: Option<(Instant, &Value)> = None;
    for result in part(state, "terminalResults")
        .into_iter()
        .flat_map(JsonMap::values)
    {
        if let Some(text) = result.get("resultExpiresAt") {
            let end = Instant::read(text, "resultExpiresAt")?;
            if end > clock && next.as_ref().is_none_or(|(next, _)| end < *next) {
                next = Some((end, text));
            }
        }
    }
    let text = next.and_then(|(_, text)| text.as_str());
    Ok(text.and_then(time::read))
}

pub(super) fn lookup(
    state: &JsonMap,
    id: &str,
    now: DateTime<Utc>,
) -> Result<Option<AgentResponse>> {
    check_identifier(&id.into(), "correlation_id")?;
    let Some(outcome) = outcome(state, id) else {
        return Ok(None);
    };
    let result = part(state, "terminalResults").and_then(|results| results.get(id));
    if let Some(result) = result {
        let end = result.get("resultExpiresAt");
        let end = end
            .map(|end| Instant::read(end, "resultExpiresAt"))
            .transpose()?;
        if end.is_none_or(|end| Instant::of(now) < end) {
            return available(result, id, outcome).map(Some);
        }
    }
    let error = Content::new(ContentKind::Error(ErrorContent {
        message: Some(EXPIRED_TEXT.to_owned()),
        error_code: Some(EXPIRED.to_owned()),
        ..ErrorContent::default()
    }));
    let mut response = AgentResponse {
        messages: vec![Message::new(Role::SYSTEM, vec![error])],
        ..AgentResponse::default()
    };
    response.additional_properties = JsonMap::from_iter([
        ("durable_status".to_owned(), "already_completed".into()),
        ("correlation_id".to_owned(), id.into()),
        ("durable_outcome".to_owned(), outcome.as_str().into()),
    ]);
    Ok(Some(response))
}

/// The saved answer. The receipt decides about the outcome, and not a word that a provider wrote into the answer.
fn available(result: &Value, id: &str, outcome: Outcome) -> Result<AgentResponse> {
    let stored = result.get("response").and_then(Value::as_object);
    let mut response =
        StoredResponse::from_json(stored.cloned().unwrap_or_default())?.response()?;
    let properties = &mut response.additional_properties;
    if matches!(status(properties), Some("accepted" | "already_completed")) {
        properties.remove("durable_status");
    }
    if let Some(old) = properties.get_mut("durable_outcome") {
        *old = outcome.as_str().into();
    }
    if outcome == Outcome::Succeeded {
        // A content in the form of the framework can be an error, and the check of the saved form does not see it.
        if status(&response.additional_properties) == Some("error")
            || errors(&response).next().is_some()
        {
            return Err(conflict());
        }
        return Ok(response);
    }

    let error = result.get("error").unwrap_or(&Value::Null);
    let text = |name: &str| {
        error
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let (message, code) = (text("message"), text("code"));
    let code = if code == EXPIRED {
        "agent_error".to_owned()
    } else {
        code
    };
    let is_blank = |text: &Option<String>| text.as_ref().is_none_or(|text| text.trim().is_empty());
    let mut has_error = false;
    for content in errors_mut(&mut response) {
        has_error = true;
        if is_blank(&content.error_code) || is_expired(content) {
            content.error_code = Some(code.clone());
        }
        if is_blank(&content.message) {
            content.message = Some(message.clone());
        }
    }
    if !has_error {
        let details = error.get("details").filter(|details| !details.is_null());
        let content = Content::new(ContentKind::Error(ErrorContent {
            message: Some(message),
            error_code: Some(code),
            error_details: details.map(|details| match details {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            }),
        }));
        response
            .messages
            .push(Message::new(Role::SYSTEM, vec![content]));
    }
    let properties = &mut response.additional_properties;
    properties.insert("durable_status".to_owned(), "error".into());
    properties.insert("correlation_id".to_owned(), id.into());
    Ok(response)
}
