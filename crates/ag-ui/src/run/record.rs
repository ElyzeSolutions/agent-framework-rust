//! The record of approvals in the session of the agent.
//!
//! The agent runs a call only when its session has the question. The session of a run is new, so the server writes the questions
//! that a person answered now. The names of the fields are the ones of the framework.

use std::collections::{BTreeSet, HashMap};

use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::{Content, FunctionCall, JsonMap, Message, Result};
use agent_framework_core::{Session, keys};
use serde_json::{Value, json};

use super::decision::Verdict;
use crate::approvals::{Approval, ApprovalStatus, ApprovalStore, ApprovalThread};
use crate::json::{first, first_text};

const PENDING: &str = "pending_approval_requests";
const GROUPS: &str = "already_approved_approval_request_groups";
const REPLACEMENT: &str = "_replacement_approval_request";

/// The call of an approval, as the agent made it, with these arguments.
fn call_of(approval: &Approval, arguments: &JsonMap) -> Content {
    let question = &approval.question;
    let mut call = FunctionCall::new(&question.call_id, &question.name, arguments.clone());
    call.id = Some(approval.occurrence_id().to_owned());
    call.hosted = question.server_label.is_some();
    call.server_name.clone_from(&question.server_label);
    let mut call = Content::from(call);
    if let Some(label) = &question.server_label {
        call = call.with_property("server_label", label.as_str());
    }
    call
}

/// The id of the request in the session, or in the workflow that asked.
pub(super) fn request_id(approval: &Approval) -> &str {
    let id = approval.question.request_id.as_ref();
    id.unwrap_or(&approval.active_id)
}

/// Is it a second question about the same call?
fn is_replacement(approval: &Approval) -> bool {
    approval.question.server_label.is_none() && approval.active_id != approval.question.interrupt_id
}

/// The decision for the agent. `keeps_questions`: the agent is a workflow, and it knows only the ids of its requests.
pub(super) fn response(verdict: &Verdict, keeps_questions: bool) -> Content {
    let approval = &verdict.approval;
    let has_own_id =
        keeps_questions || approval.question.server_label.is_some() || is_replacement(approval);
    let id = if has_own_id {
        request_id(approval)
    } else {
        approval.occurrence_id()
    };
    let call = call_of(approval, &verdict.arguments);
    Content::approval_response(id, verdict.is_yes, Some(call))
}

/// Writes the questions of these decisions into the session. A question that is there gets the arguments of the decision.
pub(super) fn write_questions(session: &Session, verdicts: &[Verdict]) -> Result<()> {
    session.update(keys::APPROVALS, |record: &mut JsonMap| {
        for verdict in verdicts {
            write_question(record, verdict);
        }
    })
}

fn write_question(record: &mut JsonMap, verdict: &Verdict) {
    let approval = &verdict.approval;
    let id = request_id(approval);
    let mut request = Content::approval_request(id, call_of(approval, &verdict.arguments));
    request = request.with_forced_arguments(approval.question.forced_arguments.clone());
    if is_replacement(approval) {
        request = request.with_property(REPLACEMENT, true);
    }
    let Ok(request) = serde_json::to_value(request) else {
        return;
    };
    let Some(pending) = list(record, PENDING) else {
        return;
    };
    match pending.iter_mut().find(|known| id_in(known) == Some(id)) {
        Some(known) => *known = request,
        None => pending.push(request),
    }
    if approval.question.siblings.is_empty() {
        return;
    }
    let siblings = Value::from(approval.question.siblings.clone());
    let Some(groups) = list(record, GROUPS) else {
        return;
    };
    if groups.iter().any(|group| has_request(group, id)) {
        return;
    }
    // Two questions of one answer wait for the same calls. They must run one time.
    let same = groups
        .iter_mut()
        .find(|group| group.get("approval_requests") == Some(&siblings));
    let ids = same.and_then(|group| group.get_mut("approval_request_ids"));
    match ids.and_then(Value::as_array_mut) {
        Some(ids) => ids.push(id.into()),
        None => groups.push(json!({"approval_request_ids": [id], "approval_requests": siblings})),
    }
}

/// Looks at the questions of the agent that no decision of this run has and whose approval is over. The agent waits for all
/// questions of one answer of the model, so such a question would keep the others from running for ever.
///
/// Gives those that the person refused or closed. The agent must hear a no. A question whose call ran already, or that nobody can
/// answer any more, goes out of the record.
pub(super) fn leftovers(
    session: &Session,
    store: &ApprovalStore,
    thread: &ApprovalThread,
    verdicts: &[Verdict],
) -> Result<Vec<Verdict>> {
    let mut over: HashMap<String, Approval> = HashMap::new();
    for approval in store.of_thread(thread) {
        let id = request_id(&approval).to_owned();
        if approval.status.is_over() {
            over.insert(id, approval);
        } else {
            over.remove(&id);
        }
    }
    for verdict in verdicts {
        over.remove(request_id(&verdict.approval));
    }
    let mut refused = Vec::new();
    if over.is_empty() || !session.contains(keys::APPROVALS) {
        return Ok(refused);
    }
    session.update(keys::APPROVALS, |record: &mut JsonMap| {
        let mut gone = BTreeSet::new();
        if let Some(pending) = list(record, PENDING) {
            pending.retain(|request| {
                let Some((id, approval)) = id_in(request).and_then(|id| over.remove_entry(id))
                else {
                    return true;
                };
                let is_no = matches!(
                    approval.status,
                    ApprovalStatus::Rejected | ApprovalStatus::Cancelled
                );
                if is_no {
                    let arguments = serde_json::from_str(&approval.question.arguments);
                    refused.push(Verdict {
                        arguments: arguments.unwrap_or_default(),
                        approval,
                        is_yes: false,
                    });
                } else {
                    gone.insert(id);
                }
                is_no
            });
        }
        if let Some(groups) = list(record, GROUPS).filter(|_| !gone.is_empty()) {
            groups.retain_mut(|group| {
                let ids = group.get_mut("approval_request_ids");
                let Some(ids) = ids.and_then(Value::as_array_mut) else {
                    return true;
                };
                ids.retain(|id| !id.as_str().is_some_and(|id| gone.contains(id)));
                !ids.is_empty()
            });
        }
    })?;
    Ok(refused)
}

fn list<'a>(record: &'a mut JsonMap, name: &str) -> Option<&'a mut Vec<Value>> {
    let place = record.entry(name).or_insert_with(|| json!([]));
    if !place.is_array() {
        *place = json!([]);
    }
    place.as_array_mut()
}

fn id_in(request: &Value) -> Option<&str> {
    request.get("id")?.as_str()
}

fn has_request(group: &Value, id: &str) -> bool {
    let ids = group.get("approval_request_ids").and_then(Value::as_array);
    ids.is_some_and(|ids| ids.iter().any(|known| known == id))
}

/// The calls that wait for this request and need no person.
pub(super) fn siblings(session: &Session, request_id: &str) -> Vec<JsonMap> {
    let record = session.get::<JsonMap>(keys::APPROVALS).ok().flatten();
    let groups = record
        .as_ref()
        .and_then(|record| record.get(GROUPS)?.as_array());
    let mut groups = groups.into_iter().flatten();
    let group = groups.find(|group| has_request(group, request_id));
    let requests = group.and_then(|group| group.get("approval_requests")?.as_array());
    let requests = requests.into_iter().flatten().filter_map(Value::as_object);
    requests.cloned().collect()
}

/// Does the agent keep a decision about this call until the others are there?
pub(super) fn is_collected(session: &Session, occurrence: &str) -> bool {
    let record = session.get::<JsonMap>(keys::APPROVALS).ok().flatten();
    let is_answer_to = |response: &Value| {
        let call = response.get("function_call");
        response
            .get("type")
            .is_some_and(|kind| kind == "function_approval_response")
            && call
                .and_then(|call| call.get("id"))
                .is_some_and(|id| id == occurrence)
    };
    record.is_some_and(|record| any(&Value::Object(record), &is_answer_to))
}

/// Is there such a value, or one inside of it?
fn any(value: &Value, test: &impl Fn(&Value) -> bool) -> bool {
    test(value)
        || match value {
            Value::Array(items) => items.iter().any(|item| any(item, test)),
            Value::Object(fields) => fields.values().any(|item| any(item, test)),
            _ => false,
        }
}

/// Brings the record of the last run back.
pub(super) fn restore(session: &Session, store: &ApprovalStore, thread: &ApprovalThread) {
    match store.session(thread) {
        Some(record) => session.set(keys::APPROVALS, record),
        None => {
            session.remove(keys::APPROVALS);
        }
    }
}

/// Keeps the record for the next run.
pub(super) fn keep(session: &Session, store: &ApprovalStore, thread: &ApprovalThread) {
    match session.get::<JsonMap>(keys::APPROVALS) {
        Ok(Some(record)) => {
            if let Err(error) = store.save_session(thread, record) {
                tracing::error!(error = %log_text(&error), "the approvals of a session were not kept");
            }
        }
        Ok(None) => store.remove_session(thread),
        Err(error) => {
            tracing::error!(error = %log_text(&error), "the approvals of a session cannot be read");
        }
    }
}

/// The ids of calls that the server still waits for. The model must not hear that they were skipped.
pub(super) fn waiting_calls(store: &ApprovalStore, thread: &ApprovalThread) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    for approval in store.of_thread(thread) {
        if approval.status.is_over() {
            continue;
        }
        ids.insert(approval.occurrence_id().to_owned());
        ids.insert(approval.question.call_id);
        ids.extend(approval.question.aliases);
        for sibling in approval.question.siblings {
            add_calls(&Value::Object(sibling), &mut ids);
        }
    }
    if let Some(record) = store.session(thread) {
        add_calls(&Value::Object(record), &mut ids);
    }
    ids
}

fn add_calls(value: &Value, ids: &mut BTreeSet<String>) {
    match value {
        Value::Array(items) => items.iter().for_each(|item| add_calls(item, ids)),
        Value::Object(fields) => {
            let is_call = fields
                .get("type")
                .is_some_and(|kind| kind == "function_call");
            if is_call {
                ids.extend(first_text(fields, &["call_id", "callId"]));
            }
            let inner = first(fields, &["function_call", "functionCall"]);
            let inner = inner.and_then(Value::as_object);
            ids.extend(inner.and_then(|call| first_text(call, &["call_id", "callId"])));
            fields.values().for_each(|item| add_calls(item, ids));
        }
        _ => {}
    }
}

/// The message with all decisions.
pub(super) fn answer_message(responses: Vec<Content>) -> Option<Message> {
    (!responses.is_empty()).then(|| Message::new("user".into(), responses))
}
