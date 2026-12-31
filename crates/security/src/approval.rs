//! What a person saw when the program asked about a call that is against the rules.

use std::fmt::Write as _;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agent_framework_core::ToolCall;
use agent_framework_core::types::{JsonMap, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::preflight::Preflight;
use crate::scope::{section, section_mut};
use crate::violation::{Violation, destination};
use crate::{Confidentiality, Label, Scope};

const PENDING: &str = "pending_policy_approvals";

/// Everything that the decision is about. When one part differs, it is another question.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Binding {
    /// The call as the person saw it, with the references.
    body_signature: String,
    /// The call as the tool gets it.
    resolved_signature: String,
    label_key: String,
    effective_label_key: String,
    destination_principal_key: String,
    session_key: String,
    disclosed_violations: Vec<String>,
}

/// A question that waits for its answer.
#[derive(Debug, Serialize, Deserialize)]
struct Record {
    #[serde(flatten)]
    binding: Binding,
    request_id: String,
    /// Seconds of the calendar, because the answer can come to another process.
    created_at: f64,
    /// The order of the questions. JSON does not keep one.
    #[serde(default)]
    number: u64,
}

/// How many questions wait, and how long.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    pub(crate) count: usize,
    pub(crate) lifetime: Option<Duration>,
}

impl Binding {
    /// `None`: a part of the call cannot be named exactly, so no answer can be about it.
    pub(crate) fn of(
        call: &ToolCall,
        preflight: &Preflight,
        violations: &[Violation],
    ) -> Option<Self> {
        let name = call.tool().name();
        let resolved = &preflight.resolved;
        let readers = destination(preflight);
        let destination_principal_key = match preflight.policy.limit {
            Some(Confidentiality::UserIdentity) => readers?.to_value().to_string(),
            _ => String::new(),
        };
        let shown = violations.iter();
        let shown = shown.map(|one| format!("{}\0{}", one.kind, one.reason));
        let mut disclosed_violations: Vec<String> = shown.collect();
        disclosed_violations.sort_unstable();
        Some(Self {
            body_signature: signature(name, &[&call.arguments]),
            resolved_signature: signature(name, &[&resolved.arguments, &resolved.values]),
            label_key: label_key(&preflight.labels.context)?,
            effective_label_key: label_key(&preflight.labels.effective())?,
            destination_principal_key,
            session_key: preflight.security.scope.id().to_owned(),
            disclosed_violations,
        })
    }
}

/// `None`: the label is for certain persons and does not name them.
fn label_key(label: &Label) -> Option<String> {
    let persons = match label.confidentiality {
        Confidentiality::UserIdentity => label.principals()?.to_value().to_string(),
        _ => String::new(),
    };
    let (integrity, confidentiality) = (label.integrity.as_str(), label.confidentiality.as_str());
    Some(format!("{integrity}/{confidentiality}/{persons}"))
}

/// A hash, so the session does not keep a second copy of a hidden content.
fn signature(name: &str, parts: &[&JsonMap]) -> String {
    let mut hash = Sha256::new();
    text(&mut hash, name);
    for part in parts {
        map(&mut hash, part);
    }
    let mut hex = String::new();
    for byte in hash.finalize() {
        // Writing to a text never fails.
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// Two different values never give the same bytes: each one starts with its kind, and each text and list with its length.
fn value(hash: &mut Sha256, value_: &Value) {
    match value_ {
        Value::Null => hash.update(b"n"),
        Value::Bool(value) => hash.update(if *value { b"t" } else { b"f" }),
        // The text of a number shows its kind: `1` and `1.0`, `0.0` and `-0.0`.
        Value::Number(number) => {
            hash.update(b"d");
            text(hash, &number.to_string());
        }
        Value::String(own) => {
            hash.update(b"s");
            text(hash, own);
        }
        Value::Array(items) => {
            hash.update(b"a");
            hash.update(items.len().to_be_bytes());
            for item in items {
                value(hash, item);
            }
        }
        Value::Object(own) => map(hash, own),
    }
}

fn map(hash: &mut Sha256, own: &JsonMap) {
    hash.update(b"o");
    hash.update(own.len().to_be_bytes());
    let mut entries: Vec<(&String, &Value)> = own.iter().collect();
    entries.sort_unstable_by_key(|(name, _)| *name);
    for (name, item) in entries {
        text(hash, name);
        value(hash, item);
    }
}

fn text(hash: &mut Sha256, own: &str) {
    hash.update(own.len().to_be_bytes());
    hash.update(own);
}

/// Uses an answer up. The answer is true one time, and only for the question that the person saw.
pub(crate) fn take(
    scope: &Scope,
    id: &str,
    request_id: &str,
    binding: &Binding,
    limits: Limits,
    now: SystemTime,
) -> Result<bool> {
    scope.change(|state| {
        let pending = section_mut(state, PENDING)?;
        prune(pending, limits, now);
        let record = pending.get(id).and_then(read);
        let fits = record
            .is_some_and(|record| record.request_id == request_id && record.binding == *binding);
        if fits {
            pending.remove(id);
        }
        Ok(fits)
    })
}

/// Remembers a question as the newest one of this call.
pub(crate) fn store(
    scope: &Scope,
    id: &str,
    request_id: &str,
    binding: Binding,
    limits: Limits,
    now: SystemTime,
) -> Result<()> {
    scope.change(|state| {
        let pending = section_mut(state, PENDING)?;
        prune(pending, limits, now);
        let last = pending.values().filter_map(read);
        let last = last.map(|record| record.number).max().unwrap_or(0);
        let record = Record {
            binding,
            request_id: request_id.to_owned(),
            created_at: seconds(now),
            number: last.saturating_add(1),
        };
        pending.insert(id.to_owned(), json!(record));
        prune(pending, limits, now);
        Ok(())
    })
}

/// Forgets the questions that a person answered with no.
pub(crate) fn forget(scope: &Scope, request_ids: &[&str]) -> Result<()> {
    if scope.look(|state| Ok(section(state, PENDING)?.is_none()))? {
        return Ok(());
    }
    scope.change(|state| {
        section_mut(state, PENDING)?.retain(|_, record| {
            read(record).is_some_and(|record| !request_ids.contains(&record.request_id.as_str()))
        });
        Ok(())
    })
}

/// A record that cannot be read allows nothing.
fn read(record: &Value) -> Option<Record> {
    Record::deserialize(record).ok()
}

/// Removes what is too old, unreadable or too much. The oldest question goes first.
fn prune(pending: &mut JsonMap, limits: Limits, now: SystemTime) {
    let now = seconds(now);
    let mut order = Vec::new();
    pending.retain(|id, record| {
        let Some(record) = read(record) else {
            return false;
        };
        let lifetime = limits.lifetime.map(|lifetime| lifetime.as_secs_f64());
        // A time far in the future is wrong too.
        if lifetime.is_some_and(|lifetime| (now - record.created_at).abs() >= lifetime) {
            return false;
        }
        order.push((record.number, id.clone()));
        true
    });
    order.sort_unstable();
    let surplus = order.len().saturating_sub(limits.count);
    for (_, id) in order.iter().take(surplus) {
        pending.remove(id);
        tracing::debug!(
            "Too many approvals of the policy wait. The oldest one does not count any more."
        );
    }
}

fn seconds(time: SystemTime) -> f64 {
    let since = time.duration_since(UNIX_EPOCH);
    since.map_or(0.0, |since| since.as_secs_f64())
}
