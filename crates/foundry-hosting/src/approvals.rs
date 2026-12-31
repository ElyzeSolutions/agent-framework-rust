//! Questions for an approval, as the caller of a host sees them.
//!
//! The caller gets a new id for each question. The id stands for one question at one time. When the agent asks again with the same id of
//! its own, an answer to the first question does not count for the second one. The call that runs always comes from the session.

use std::collections::{BTreeMap, BTreeSet};

use agent_framework_core::types::{Content, Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{Session, keys};
use agent_framework_engine::{
    collected_approval_ids, pending_approval_ids, pending_approvals, queued_approval_ids,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::InvalidHostedRequest;

/// On a saved question: the id of this occurrence. The caller never sees it.
const OCCURRENCE: &str = "_foundry_approval_occurrence";
/// In the session: which question each id of the caller means.
const ALIASES: &str = "_foundry_approval_aliases";
const PENDING: &str = "pending_approval_requests";
const NOT_PENDING: &str = "An approval reply does not match a pending approval request.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Alias {
    request_id: String,
    occurrence_id: String,
}

type Aliases = BTreeMap<String, Alias>;

/// One answer of the caller. A protocol fills it from its own form.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ApprovalReply {
    /// The id that the caller got.
    pub id: String,
    /// Yes or no. `None` when the caller wrote something else.
    pub approved: Option<bool>,
}

impl ApprovalReply {
    /// The answer to the question with this id. `None`: the caller did not say yes or no.
    #[must_use]
    pub fn new(id: impl Into<String>, approved: Option<bool>) -> Self {
        Self {
            id: id.into(),
            approved,
        }
    }
}

/// The questions of a session, read one time.
struct Open {
    /// In the order of the agent.
    pending: Vec<Content>,
    ids: BTreeSet<String>,
}

fn id_of(request: &Content) -> &str {
    let request = request.as_approval_request();
    request.map_or("", |request| &request.id)
}

fn occurrence(request: &Content) -> Option<&str> {
    let id = request.additional_properties.get(OCCURRENCE)?.as_str()?;
    Some(id).filter(|id| !id.is_empty())
}

impl Open {
    fn read(session: &Session) -> Result<Self> {
        let mut by_id = pending_approvals(session)?;
        let ids = pending_approval_ids(session)?;
        // The map has the order of the ids. The caller wants the one of the agent.
        let order: Vec<String> = session.read::<JsonMap, _>(keys::APPROVALS, |record| {
            let pending = record.and_then(|record| record.get(PENDING)?.as_array());
            let ids = pending
                .into_iter()
                .flatten()
                .filter_map(|request| request.get("id")?.as_str());
            ids.map(str::to_owned).collect()
        })?;
        let pending = order.iter().filter_map(|id| by_id.remove(id)).collect();
        Ok(Self { pending, ids })
    }

    fn get(&self, id: &str) -> Option<&Content> {
        self.pending.iter().find(|request| id_of(request) == id)
    }

    /// The questions that a caller got and did not answer, with their occurrences.
    fn issued(&self, session: &Session) -> Result<BTreeMap<&str, &str>> {
        let collected = collected_approval_ids(session)?;
        let open = self.pending.iter().filter(|request| {
            let id = id_of(request);
            self.ids.contains(id) && !collected.contains(id)
        });
        Ok(open
            .filter_map(|request| Some((id_of(request), occurrence(request)?)))
            .collect())
    }

    /// The ids of the caller for questions that are still open. An id of an earlier occurrence stays, so that its answer is refused
    /// and does not look unknown.
    fn aliases(&self, session: &Session) -> Result<Option<Aliases>> {
        let Some(saved) = session.get::<Value>(ALIASES)? else {
            return Ok(None);
        };
        let Value::Object(saved) = saved else {
            return Ok(None);
        };
        let aliases = saved.into_iter().filter_map(|(id, alias)| {
            let alias: Alias = serde_json::from_value(alias).ok()?;
            self.ids.contains(&alias.request_id).then_some((id, alias))
        });
        Ok(Some(aliases.collect()))
    }
}

/// All questions that a run left in the session, in the order of the agent. A question that nobody asked the caller yet is there too.
///
/// # Errors
///
/// The session is damaged.
pub fn waiting_approvals(session: &Session) -> Result<Vec<Content>> {
    Ok(Open::read(session)?.pending)
}

/// The questions of a session that a caller can answer now.
#[derive(Debug, Default)]
pub struct OpenApprovals {
    /// The questions and their occurrences, by the id of the agent.
    questions: BTreeMap<String, (Content, String)>,
    /// The id of the agent for each id of the caller.
    ids: BTreeMap<String, String>,
}

impl OpenApprovals {
    /// Reads the questions of a session.
    ///
    /// # Errors
    ///
    /// The session is damaged.
    pub fn of(session: &Session) -> Result<Self> {
        let open = Open::read(session)?;
        let issued = open.issued(session)?;
        let aliases = open.aliases(session)?.unwrap_or_default();
        let is_current =
            |alias: &Alias| issued.get(&*alias.request_id) == Some(&&*alias.occurrence_id);
        let ids = aliases.into_iter().filter(|(_, alias)| is_current(alias));
        let ids = ids.map(|(id, alias)| (id, alias.request_id)).collect();
        let questions = open.pending.iter().filter_map(|request| {
            let occurrence = (*issued.get(id_of(request))?).to_owned();
            Some((id_of(request).to_owned(), (request.clone(), occurrence)))
        });
        Ok(Self {
            questions: questions.collect(),
            ids,
        })
    }

    /// The question for an id of the caller, with the id of its occurrence.
    #[must_use]
    pub fn find(&self, id: &str) -> Option<(&Content, &str)> {
        self.get(self.ids.get(id)?)
    }

    /// The question for an id of the agent.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<(&Content, &str)> {
        let (request, occurrence) = self.questions.get(id)?;
        Some((request, occurrence))
    }

    /// The ids of the agent for all questions. A caller answers all of them together.
    pub fn ids(&self) -> impl ExactSizeIterator<Item = &str> {
        self.questions.keys().map(String::as_str)
    }
}

/// A question that got a new id for the caller.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct IssuedApproval {
    /// The id for the caller.
    pub id: String,
    /// The id of the agent.
    pub request_id: String,
    /// This occurrence of the question. The caller never sees it.
    pub occurrence: String,
}

fn wrong_output(text: &str) -> Error {
    Error::new(ErrorKind::AgentInvalidResponse, text)
}

/// The form of a question that two copies share.
fn comparable(request: &Content) -> Option<Value> {
    let mut request = request.detached();
    request.additional_properties.remove(OCCURRENCE);
    serde_json::to_value(request).ok()
}

/// Gives each question of a run a new id for the caller, and keeps the ids in the session. Save the session before the caller reads
/// them.
///
/// # Errors
///
/// The questions are not the open ones of the session. A question that nobody can answer must not go out.
pub fn issue_approvals(session: &Session, emitted: &[Content]) -> Result<Vec<Content>> {
    let issued = issue_approvals_as(session, emitted, || format!("apr_{}", random()))?;
    let issued = emitted.iter().zip(issued);
    Ok(issued
        .map(|(request, issued)| for_caller(request, &issued.id))
        .collect())
}

/// The same for a protocol that has its own form of ids. The answer has the order of the questions.
///
/// # Errors
///
/// The same as for [`issue_approvals`].
pub fn issue_approvals_as(
    session: &Session,
    emitted: &[Content],
    mut new_id: impl FnMut() -> String,
) -> Result<Vec<IssuedApproval>> {
    let open = Open::read(session)?;
    let queued = queued_approval_ids(session)?;
    let mut occurrences = BTreeMap::new();
    let mut new = BTreeMap::new();
    for request in emitted {
        let id = id_of(request);
        let is_open = open.ids.contains(id);
        if is_open && queued.contains(id) {
            return Err(wrong_output(
                "The agent emitted an approval request that is not currently pending.",
            ));
        }
        let recorded = open.get(id).filter(|_| is_open && !id.is_empty());
        let same = recorded.filter(|recorded| {
            comparable(recorded).is_some_and(|it| Some(it) == comparable(request))
        });
        let recorded = same.ok_or_else(|| {
            wrong_output(
                "The agent emitted an approval request without matching native pending state. Use native agent/session approval \
                 handling before the run completes.",
            )
        })?;
        let occurrence = occurrence(recorded).map_or_else(
            || {
                let occurrence = random();
                new.insert(id, occurrence.clone());
                occurrence
            },
            str::to_owned,
        );
        if occurrences.insert(id, occurrence).is_some() {
            return Err(wrong_output(
                "The agent emitted duplicate approval requests.",
            ));
        }
    }
    let is_missing = |id: &&String| {
        let known = open.get(id).and_then(occurrence).is_some();
        !queued.contains(*id) && !known && !new.contains_key(id.as_str())
    };
    if open.ids.iter().any(|id| is_missing(&id)) {
        return Err(wrong_output(
            "The agent must emit every unqueued pending approval request in the batch.",
        ));
    }
    write_occurrences(session, &new)?;
    let mut aliases = open.aliases(session)?.unwrap_or_default();
    let mut issued = Vec::with_capacity(emitted.len());
    for id in emitted.iter().map(id_of) {
        let Some(occurrence) = occurrences.remove(id) else {
            continue;
        };
        let caller_id = new_id();
        let alias = Alias {
            request_id: id.to_owned(),
            occurrence_id: occurrence.clone(),
        };
        aliases.insert(caller_id.clone(), alias);
        issued.push(IssuedApproval {
            id: caller_id,
            request_id: id.to_owned(),
            occurrence,
        });
    }
    session.set(ALIASES, aliases);
    Ok(issued)
}

fn random() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

fn write_occurrences(session: &Session, new: &BTreeMap<&str, String>) -> Result<()> {
    if new.is_empty() {
        return Ok(());
    }
    session.update::<JsonMap, _>(keys::APPROVALS, |record| {
        let pending = record.get_mut(PENDING).and_then(Value::as_array_mut);
        for request in pending.into_iter().flatten() {
            let id = request.get("id").and_then(Value::as_str);
            let Some(occurrence) = id.and_then(|id| new.get(id)) else {
                continue;
            };
            let Some(request) = request.as_object_mut() else {
                continue;
            };
            let properties = request
                .entry("additional_properties")
                .or_insert_with(|| Value::Object(JsonMap::new()));
            if let Some(properties) = properties.as_object_mut() {
                properties.insert(OCCURRENCE.to_owned(), Value::from(occurrence.as_str()));
            }
        }
    })
}

fn for_caller(request: &Content, caller_id: &str) -> Content {
    let mut copy = request.detached();
    copy.additional_properties.remove(OCCURRENCE);
    if let Some(request) = copy.as_approval_request_mut() {
        caller_id.clone_into(&mut request.id);
    }
    copy
}

/// The questions that wait for an answer, with the last ids that the caller got. A run that asks nothing new and leaves questions open
/// sends them again.
///
/// # Errors
///
/// The session is damaged.
pub fn unanswered_approvals(session: &Session) -> Result<Vec<Content>> {
    let open = Open::read(session)?;
    let issued = open.issued(session)?;
    let aliases: Vec<(String, Alias)> = open
        .aliases(session)?
        .unwrap_or_default()
        .into_iter()
        .collect();
    let request = |request: &Content| {
        let id = id_of(request);
        let current = issued.get(id)?;
        let mut same = aliases
            .iter()
            .filter(|(_, alias)| alias.request_id == id && alias.occurrence_id == **current);
        let (caller_id, _) = same.next_back()?;
        Some(for_caller(request, caller_id))
    };
    Ok(open.pending.iter().filter_map(request).collect())
}

/// Compares the answers of a caller with the open questions, and gives the decisions for the agent. It changes nothing: the run uses the
/// decisions, and the save of the session ends the questions.
///
/// # Errors
///
/// An answer has an [`InvalidHostedRequest`] when it means no open question, when there are two for one question, when it says neither
/// yes nor no, and when a question has no answer.
pub fn bind_approvals(session: &Session, replies: &[ApprovalReply]) -> Result<Vec<Content>> {
    let open = Open::read(session)?;
    let issued = open.issued(session)?;
    let aliases = open.aliases(session)?.unwrap_or_default();
    let mut answered = BTreeSet::new();
    let mut decisions = Vec::with_capacity(replies.len());
    for reply in replies {
        let request = aliases.get(&reply.id).and_then(|alias| {
            let is_current = issued.get(&*alias.request_id) == Some(&&*alias.occurrence_id);
            open.get(&alias.request_id).filter(|_| is_current)
        });
        let request = request.ok_or_else(|| InvalidHostedRequest::continuation(NOT_PENDING))?;
        if !answered.insert(id_of(request)) {
            let text = "Duplicate approval replies are not allowed.";
            return Err(InvalidHostedRequest::continuation(text).into());
        }
        let approved = reply.approved.ok_or_else(|| {
            InvalidHostedRequest::turn("An approval reply requires a boolean decision.")
        })?;
        let call = request.as_approval_request();
        let call = call.map(|request| request.function_call.detached());
        decisions.push(Content::approval_response(id_of(request), approved, call));
    }
    if answered.len() != issued.len() {
        let text = "Answer exactly the complete pending approval request batch that was issued.";
        return Err(InvalidHostedRequest::continuation(text).into());
    }
    Ok(decisions)
}

/// Drops the ids of the caller for questions that are not open any more. Call it before a save.
///
/// # Errors
///
/// The session is damaged.
pub fn prune_approvals(session: &Session) -> Result<()> {
    if let Some(aliases) = Open::read(session)?.aliases(session)? {
        session.set(ALIASES, aliases);
    }
    Ok(())
}

/// A copy of the session in which nobody can answer the open questions any more. Save it after [`bind_approvals`] and before the run.
///
/// The run can execute a tool for the answer. When the process ends before the save after the run, the saved session must not take the
/// same answer again, because the tool would run a second time. The save also fails when another container used the answer first.
///
/// # Errors
///
/// The session cannot be copied.
pub fn close_approvals(session: &Session) -> Result<Session> {
    let copy: Session = serde_json::from_value(serde_json::to_value(session)?)?;
    copy.set(ALIASES, Aliases::new());
    Ok(copy)
}
