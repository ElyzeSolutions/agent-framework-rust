//! What the session keeps for the approvals. Each step changes the session at once, so a dropped run leaves a whole state.

use std::collections::BTreeSet;

use agent_framework_core::types::{Content, JsonMap, Result};
use agent_framework_core::{Session, keys};
use agent_framework_engine::{bind_approval, bound_request_id, pending_approval_ids};
use serde::{Deserialize, Serialize};

use super::ToolApprovalRule;
use super::answer::take_scope;

/// The value of the key. With its normal name, the tool loop keeps its own record beside it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Saved {
    /// What a person allowed for later calls.
    #[serde(default)]
    rules: Vec<ToolApprovalRule>,
    /// The requests that the caller did not see yet.
    #[serde(default)]
    queued_approval_requests: Vec<Content>,
    /// The answers that wait until each request has one.
    #[serde(default)]
    collected_approval_responses: Vec<Content>,
    #[serde(flatten)]
    other: JsonMap,
}

/// The state of one session under one key.
#[derive(Clone)]
pub(super) struct State {
    pub(super) session: Session,
    pub(super) key: String,
}

impl State {
    fn look<O>(&self, look: impl FnOnce(&Saved) -> O) -> Result<O> {
        self.session
            .read(&self.key, |saved: Option<&Saved>| match saved {
                Some(saved) => look(saved),
                None => look(&Saved::default()),
            })
    }

    fn change<O>(&self, change: impl FnOnce(&mut Saved) -> O) -> Result<O> {
        self.session.update(&self.key, change)
    }

    pub(super) fn rules(&self) -> Result<Vec<ToolApprovalRule>> {
        self.look(|saved| saved.rules.clone())
    }

    pub(super) fn queued(&self) -> Result<Vec<Content>> {
        self.look(|saved| saved.queued_approval_requests.clone())
    }

    pub(super) fn has_answers(&self) -> Result<bool> {
        self.look(|saved| !saved.collected_approval_responses.is_empty())
    }

    /// Adds a rule when no equal one is there.
    pub(super) fn add_rule(&self, rule: ToolApprovalRule) -> Result<()> {
        self.change(|saved| {
            if !saved.rules.contains(&rule) {
                saved.rules.push(rule);
            }
        })
    }

    /// Removes a rule. The answer says whether it was there.
    pub(super) fn remove_rule(&self, rule: &ToolApprovalRule) -> Result<bool> {
        self.change(|saved| {
            let before = saved.rules.len();
            saved.rules.retain(|known| known != rule);
            saved.rules.len() < before
        })
    }

    /// Takes an answer of the caller. It counts only for a request that waits and that the caller saw, and only the first answer to a
    /// request counts. A yes with a scope makes a rule for the call of the record.
    pub(super) fn collect(&self, answer: &Content) -> Result<()> {
        let Some(mut answer) = bind_approval(&self.session, answer)? else {
            tracing::warn!(
                "an approval response belongs to no request that waits; it has no effect"
            );
            return Ok(());
        };
        let scope = take_scope(&mut answer);
        let rule = match (scope, answer.as_approval_response()) {
            (Some(scope), Some(response)) if response.approved => {
                let call = response.function_call.as_deref();
                let call = call.and_then(Content::as_function_call);
                call.map(|call| ToolApprovalRule::of_call(call, scope))
                    .transpose()?
            }
            _ => None,
        };
        self.change(|saved| {
            let id = answer_id(&answer);
            if saved
                .queued_approval_requests
                .iter()
                .any(|request| request_id(request) == id)
            {
                tracing::warn!(
                    "an approval response came before its request was shown; the request still waits"
                );
                return;
            }
            let collected = &mut saved.collected_approval_responses;
            if collected.iter().any(|known| answer_id(known) == id) {
                tracing::warn!("a request has an answer already; the first one counts");
                return;
            }
            collected.push(answer);
            if let Some(rule) = rule
                && !saved.rules.contains(&rule)
            {
                saved.rules.push(rule);
            }
        })
    }

    /// A yes without a person. `None`: the session does not know the request, so nothing would run.
    pub(super) fn yes_to(&self, request: &Content) -> Result<Option<Content>> {
        let mut request = request.detached();
        super::answer::without_scope(&mut request);
        bind_approval(&self.session, &request.to_approval_response(true)?)
    }

    /// Keeps what was decided about new requests. The ones without a decision wait until the caller sees them.
    pub(super) fn sort(&self, approved: Vec<Content>, open: Vec<Content>) -> Result<()> {
        self.change(|saved| {
            let ids: BTreeSet<_> = approved.iter().map(answer_id).collect();
            saved
                .queued_approval_requests
                .retain(|request| !ids.contains(request_id(request)));
            saved.queued_approval_requests.extend(open);
            saved.collected_approval_responses.extend(approved);
        })
    }

    /// Takes the next request that the caller must see.
    pub(super) fn next_request(&self) -> Result<Option<Content>> {
        if self.look(|saved| saved.queued_approval_requests.is_empty())? {
            return Ok(None);
        }
        self.change(|saved| {
            let queue = &mut saved.queued_approval_requests;
            (!queue.is_empty()).then(|| queue.remove(0))
        })
    }

    /// The caller sees these requests now, so it can answer them.
    pub(super) fn show(&self, ids: &BTreeSet<&str>) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        self.change(|saved| {
            saved
                .queued_approval_requests
                .retain(|request| !ids.contains(request_id(request)));
        })
    }

    /// Takes the answers for the next round. The ones that the round did not use come back when the value is dropped.
    pub(super) fn take_answers(&self) -> Result<Taken> {
        let answers = if self.has_answers()? {
            self.change(|saved| std::mem::take(&mut saved.collected_approval_responses))?
        } else {
            Vec::new()
        };
        Ok(Taken {
            state: self.clone(),
            answers,
        })
    }
}

/// Answers that a round got.
pub(super) struct Taken {
    state: State,
    pub(super) answers: Vec<Content>,
}

impl Drop for Taken {
    /// A run that broke before it used the answers must not lose the word of a person.
    fn drop(&mut self) {
        if self.answers.is_empty() {
            return;
        }
        let kept = pending_approval_ids(&self.state.session).and_then(|waiting| {
            let mut unused = std::mem::take(&mut self.answers);
            unused.retain(|answer| waiting.contains(answer_id(answer)));
            if unused.is_empty() {
                return Ok(());
            }
            self.state.change(|saved| {
                let collected = &mut saved.collected_approval_responses;
                unused.retain(|answer| {
                    let id = answer_id(answer);
                    !collected.iter().any(|known| answer_id(known) == id)
                });
                collected.splice(0..0, unused);
            })
        });
        if let Err(error) = kept {
            tracing::warn!(%error, "the answers of a person are lost; the requests still wait");
        }
    }
}

/// Lets the tool loop count all rounds as one run. The counters go when nothing waits any more.
pub(super) struct OneBudget(Session);

impl OneBudget {
    pub(super) fn begin(session: &Session) -> Self {
        if !session.contains(keys::BUDGET) {
            session.set(keys::BUDGET, JsonMap::new());
        }
        Self(session.clone())
    }
}

impl Drop for OneBudget {
    fn drop(&mut self) {
        // A run that failed did not remove them, and the next run must not begin with them.
        if self.0.contains(keys::BUDGET)
            && pending_approval_ids(&self.0).is_ok_and(|waiting| waiting.is_empty())
        {
            self.0.remove(keys::BUDGET);
        }
    }
}

/// The id of the request that an answer belongs to.
fn answer_id(answer: &Content) -> &str {
    bound_request_id(answer).unwrap_or_else(|| {
        answer
            .as_approval_response()
            .map_or("", |answer| answer.id.as_str())
    })
}

/// The id of a request.
pub(super) fn request_id(request: &Content) -> &str {
    request
        .as_approval_request()
        .map_or("", |request| request.id.as_str())
}
