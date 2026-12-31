//! Who said yes or no to which call.
//!
//! The session keeps the last decisions. They also say which call at a service an answered question belongs to.

use std::collections::{BTreeMap, BTreeSet};
use std::time::SystemTime;

use agent_framework_core::Session;
use agent_framework_core::types::{Arguments, JsonMap};
use agent_framework_foundry_hosting::OpenApprovals;
use agent_framework_transport::iso_time;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use super::session::value;
use crate::convert::{filled, text};
use crate::failure::{Failure, Result};

const DONE: &str = "_foundry_approval_decisions";
const STAGED: &str = "_foundry_pending_approval_decisions";
/// How many decisions a session keeps.
const MOST: usize = 100;

fn damaged() -> Failure {
    Failure::broken("The stored pending approval decision state is invalid.")
}

/// The answers of a caller, as records for the log. `ids` has the id of the agent for each id of the caller.
pub(crate) fn candidates<'a>(
    open: &OpenApprovals,
    answers: impl Iterator<Item = &'a JsonMap>,
    ids: &BTreeMap<String, String>,
    response_id: &str,
    user: Option<&str>,
) -> Vec<JsonMap> {
    let record = |answer: &'a JsonMap| {
        let caller_id = text(answer, "approval_request_id")?;
        let id = ids.get(caller_id)?;
        let (request, occurrence) = open.get(id)?;
        let call = request.as_approval_request()?;
        let call = call.function_call.as_function_call()?;
        let record = json!({
            "approval_request_id": caller_id,
            "request_id": id,
            "occurrence_id": occurrence,
            "call_id": call.call_id,
            "name": call.name,
            "arguments_sha256": hash(call.arguments.as_ref()),
            "approved": answer.get("approve"),
            "approver_user_id": user,
            "response_id": response_id,
        });
        let mut record = record.as_object().cloned()?;
        if let Some(server) = call.server_name.as_deref().filter(|name| !name.is_empty()) {
            record.insert("server_label".to_owned(), json!(server));
        }
        if let Some(reason) = filled(answer, "reason") {
            record.insert("reason".to_owned(), json!(reason));
        }
        Some(record)
    };
    answers.filter_map(record).collect()
}

/// The SHA-256 of the arguments. Two texts with the same values have the same one, because the keys are in order.
fn hash(arguments: Option<&Arguments>) -> String {
    let value = match arguments {
        Some(Arguments::Text(text)) => {
            serde_json::from_str(text).unwrap_or_else(|_| Value::from(text.as_str()))
        }
        Some(Arguments::Map(map)) => Value::Object(map.clone()),
        None => Value::Null,
    };
    let mut text = String::new();
    write_in_order(&value, &mut text);
    let hash = Sha256::digest(text.as_bytes());
    hash.iter()
        .fold(String::with_capacity(64), |mut text, byte| {
            use std::fmt::Write as _;
            // A `String` takes each text.
            let _ = write!(text, "{byte:02x}");
            text
        })
}

fn write_in_order(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            out.push('{');
            let keys: BTreeSet<&String> = map.keys().collect();
            for (index, key) in keys.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_text(key, out);
                out.push(':');
                write_in_order(map.get(key).unwrap_or(&Value::Null), out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_in_order(item, out);
            }
            out.push(']');
        }
        Value::String(text) => write_text(text, out),
        other => out.push_str(&other.to_string()),
    }
}

/// Python writes only ASCII, and both must have the same hash.
fn write_text(text: &str, out: &mut String) {
    use std::fmt::Write as _;
    for letter in Value::from(text).to_string().chars() {
        if letter.is_ascii() {
            out.push(letter);
            continue;
        }
        for unit in letter.encode_utf16(&mut [0; 2]) {
            // A `String` takes each text.
            let _ = write!(out, "\\u{unit:04x}");
        }
    }
}

fn staged(session: &Session) -> Result<BTreeMap<String, Vec<JsonMap>>> {
    let Some(state) = value(session, STAGED)? else {
        return Ok(BTreeMap::new());
    };
    serde_json::from_value(state).map_err(|_| damaged())
}

fn keep_staged(session: &Session, staged: &BTreeMap<String, Vec<JsonMap>>) {
    if staged.is_empty() {
        session.remove(STAGED);
    } else {
        session.set(STAGED, json!(staged));
    }
}

/// Keeps decisions until the run used them.
pub(crate) fn stage(session: &Session, candidates: &[JsonMap], response_id: &str) -> Result<()> {
    if candidates.is_empty() {
        return Ok(());
    }
    let mut all = staged(session)?;
    let own = all.entry(response_id.to_owned()).or_default();
    for candidate in candidates {
        let occurrence = text(candidate, "occurrence_id");
        own.retain(|known| text(known, "occurrence_id") != occurrence);
        own.push(candidate.clone());
    }
    keep_staged(session, &all);
    Ok(())
}

fn done(session: &Session) -> Result<Vec<JsonMap>> {
    let Some(Value::Array(records)) = value(session, DONE)? else {
        return Ok(Vec::new());
    };
    let records = records.into_iter().filter_map(crate::request::into_map);
    Ok(records.collect())
}

/// Moves the decisions whose question is not open any more into the log. At the end of a turn the others go away.
pub(crate) fn record(session: &Session, response_id: &str, is_end: bool) -> Result<()> {
    let mut all = staged(session)?;
    let own = all.remove(response_id).unwrap_or_default();
    if own.is_empty() {
        return Ok(());
    }
    let open = OpenApprovals::of(session)?;
    let is_open = |record: &JsonMap| {
        let now = text(record, "request_id").and_then(|id| open.get(id));
        now.is_some_and(|(_, occurrence)| text(record, "occurrence_id") == Some(occurrence))
    };
    let (mut remaining, consumed): (Vec<_>, Vec<_>) = own.into_iter().partition(is_open);
    if is_end {
        remaining.clear();
    }
    let mut records = done(session)?;
    let decided = iso_time(SystemTime::now(), 6);
    for mut record in consumed {
        let same = ["response_id", "request_id", "occurrence_id"];
        if records
            .iter()
            .any(|known| same.iter().all(|key| known.get(*key) == record.get(*key)))
        {
            continue;
        }
        record.insert("decided_at".to_owned(), json!(decided));
        records.push(record);
    }
    if !records.is_empty() {
        let records = records.split_off(records.len().saturating_sub(MOST));
        session.set(DONE, json!(records));
    }
    if !remaining.is_empty() {
        all.insert(response_id.to_owned(), remaining);
    }
    keep_staged(session, &all);
    Ok(())
}

/// The id of the caller for each question that this answer decides.
pub(super) fn of_answer(session: &Session, response_id: &str) -> Result<BTreeMap<String, String>> {
    let mut records = done(session)?;
    records.extend(staged(session)?.into_values().flatten());
    let own = records
        .iter()
        .filter(|record| text(record, "response_id") == Some(response_id));
    let ids = own.filter_map(|record| {
        let id = text(record, "request_id")?;
        Some((
            id.to_owned(),
            text(record, "approval_request_id")?.to_owned(),
        ))
    });
    Ok(ids.collect())
}

/// The id of the agent for each question that somebody answered. An id that means two questions is not there.
pub(super) fn answered(session: Option<&Session>) -> Result<BTreeMap<String, String>> {
    let Some(session) = session else {
        return Ok(BTreeMap::new());
    };
    let mut records = done(session)?;
    // The names of one version only. A damaged list is no reason to fail here.
    records.extend(staged(session).unwrap_or_default().into_values().flatten());
    let mut ids: BTreeMap<String, Option<String>> = BTreeMap::new();
    for record in &records {
        let caller_id = filled(record, "approval_request_id");
        let Some((caller_id, id)) = caller_id.zip(filled(record, "request_id")) else {
            continue;
        };
        ids.entry(caller_id.to_owned())
            .and_modify(|known| {
                if known.as_deref() != Some(id) {
                    *known = None;
                }
            })
            .or_insert_with(|| Some(id.to_owned()));
    }
    Ok(ids
        .into_iter()
        .filter_map(|(caller_id, id)| Some((caller_id, id?)))
        .collect())
}
