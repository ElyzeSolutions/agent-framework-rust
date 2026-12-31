//! The permissions of one run, from the decision of the person to the result of the call.
//!
//! The agent runs the calls. This part only watches: a call that starts uses its permission, and a result settles it. Whatever
//! way the run ends, also when somebody drops it, no permission stays in use.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::{Content, Error, ErrorKind};
use agent_framework_core::{ChatContext, Halt, MiddlewareSet, ToolCall, ToolError, from_fn};

use super::watch::Watch;
use crate::approvals::{
    Approval, ApprovalId, ApprovalOwner, ApprovalStatus, ApprovalStore, Permit,
};

/// One permission, and the ids under which the agent knows its call.
struct Held {
    permit: Permit,
    question: String,
    occurrence: String,
    call_id: String,
    /// The decision, as the agent got it.
    response: Content,
    is_yes: bool,
    /// The person decided in an earlier run, and the agent kept the decision.
    is_kept: bool,
    /// The tool asked the person before it did its work.
    is_paused: bool,
}

/// What a result of a tool means for an approval.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Settled {
    /// A person approved the call, and it ran.
    Approved(ApprovalOwner),
    /// A person refused the call.
    Refused,
}

struct Shared {
    store: Arc<ApprovalStore>,
    /// The permissions without an end.
    open: Mutex<Vec<Held>>,
    /// Calls that a person refused.
    refused: Mutex<Vec<String>>,
    /// What the middleware of the run saw.
    seen: Mutex<Seen>,
    beside: Mutex<Beside>,
}

/// The calls that waited beside the approved ones.
#[derive(Default)]
struct Beside {
    /// The approval that keeps their results.
    keeper: Option<ApprovalId>,
    /// Results from before the end of the approved call.
    early: Vec<Content>,
}

#[derive(Default, Clone, Copy)]
struct Seen {
    /// The agent works with the middleware of the run.
    is_framework: bool,
    /// The model was called, but nobody had run the approved call.
    is_disabled: bool,
}

/// The permissions of one run. When it is dropped, those without an end go back or become uncertain.
pub(super) struct Permits(Arc<Shared>);

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Drop for Permits {
    fn drop(&mut self) {
        for held in lock(&self.0.open).drain(..) {
            self.0.give_back(&held);
        }
    }
}

impl Permits {
    pub(super) fn new(store: &Arc<ApprovalStore>) -> Self {
        Self(Arc::new(Shared {
            store: Arc::clone(store),
            open: Mutex::default(),
            refused: Mutex::default(),
            seen: Mutex::default(),
            beside: Mutex::default(),
        }))
    }

    /// Takes a permission before anything else can fail.
    pub(super) fn hold(
        &self,
        permit: Permit,
        approval: &Approval,
        response: Content,
        is_kept: bool,
    ) {
        let is_yes = response
            .as_approval_response()
            .is_some_and(|it| it.approved);
        lock(&self.0.open).push(Held {
            permit,
            question: approval.active_id.clone(),
            occurrence: approval.occurrence_id().to_owned(),
            call_id: approval.question.call_id.clone(),
            response,
            is_yes,
            is_kept,
            is_paused: false,
        });
    }

    /// Is there a permission from the answer to this question?
    pub(super) fn has_question(&self, id: &str) -> bool {
        lock(&self.0.open).iter().any(|held| held.question == id)
    }

    /// Remembers a call that a person refused. Its result is for the model, not for the screen.
    pub(super) fn refuse(&self, occurrence: &str) {
        lock(&self.0.refused).push(occurrence.to_owned());
    }

    /// The names of the approved tools that this server must run.
    pub(super) fn local_tools(&self) -> Vec<String> {
        let open = lock(&self.0.open);
        let local = open
            .iter()
            .filter(|held| held.permit.owner == ApprovalOwner::Local && held.is_yes);
        local.map(|held| held.permit.name.clone()).collect()
    }

    /// Gives all permissions back. Nothing started. With `fresh` the questions get their full time again.
    pub(super) fn release(&self, fresh: bool) {
        for held in lock(&self.0.open).drain(..) {
            if self.0.store.release(&held.permit, fresh).is_err() {
                self.0.store.recover(&held.permit);
            }
        }
    }

    /// Did the agent call the model without a run of the approved call? Then it runs no tools at all.
    pub(super) fn is_disabled(&self) -> bool {
        lock(&self.0.seen).is_disabled
    }

    /// The middleware that sees when a call starts.
    pub(super) fn middleware(&self) -> MiddlewareSet {
        let (chat, tool) = (Arc::clone(&self.0), Arc::clone(&self.0));
        MiddlewareSet::new()
            .with_chat(Watch(from_fn(move |context: &mut ChatContext, next| {
                let started = chat.before_model(context);
                Box::pin(async move {
                    started.map_err(Halt::Fail)?;
                    next.run(context).await
                })
            })))
            .with_tool(Watch(from_fn(move |call: &mut ToolCall, next| {
                let shared = Arc::clone(&tool);
                Box::pin(async move {
                    lock(&shared.seen).is_framework = true;
                    let permit = shared.start(call)?;
                    let end = next.run(call).await;
                    if let (Some(permit), Err(ToolError::NeedsInput(_))) = (&permit, &end) {
                        shared.pause(permit);
                    }
                    end
                })
            })))
    }

    /// Settles the approval of the call that has this result.
    pub(super) fn settle(&self, content: &Content) -> Option<Settled> {
        let result = content.as_function_result()?;
        let is_same = |occurrence: &str, call_id: &str| match &result.id {
            Some(id) => id == occurrence,
            None => result.call_id == call_id,
        };
        let held = {
            let mut open = lock(&self.0.open);
            let place = open
                .iter()
                .position(|held| is_same(&held.occurrence, &held.call_id));
            place.map(|place| open.remove(place))
        };
        let Some(held) = held else {
            let mut refused = lock(&self.0.refused);
            let place = refused
                .iter()
                .position(|id| Some(id) == result.id.as_ref())?;
            refused.remove(place);
            return Some(Settled::Refused);
        };
        self.0.finish(&held, content);
        Some(if held.is_yes {
            Settled::Approved(held.permit.owner)
        } else {
            Settled::Refused
        })
    }

    /// Keeps the result of a call that waited beside the approved ones, so that the same yes shows it again.
    pub(super) fn keep_beside(&self, content: &Content) {
        let mut beside = lock(&self.0.beside);
        match beside.keeper {
            Some(keeper) => self.0.store.add_result(keeper, content.detached()),
            None => beside.early.push(content.detached()),
        }
    }

    /// The response of the person to the call with this result.
    pub(super) fn response_to(&self, content: &Content) -> Option<Content> {
        let result = content.as_function_result()?;
        let open = lock(&self.0.open);
        let held = open.iter().find(|held| match &result.id {
            Some(id) => *id == held.occurrence,
            None => held.call_id == result.call_id,
        })?;
        Some(held.response.clone())
    }

    /// The agent asks again about a call that a person approved. The answer is no when it is a new question.
    pub(super) fn ask_again(
        &self,
        occurrence: Option<&str>,
        request_id: &str,
        arguments: &str,
    ) -> bool {
        let held = {
            let mut open = lock(&self.0.open);
            let place = open
                .iter()
                .position(|held| Some(held.occurrence.as_str()) == occurrence);
            place.map(|place| open.remove(place))
        };
        let Some(held) = held else {
            return false;
        };
        let asked = self.0.store.ask_again(&held.permit, request_id, arguments);
        if let Err(error) = asked {
            tracing::warn!(error = %log_text(&error), "a second question about a call has no place in the store");
            self.0.store.recover(&held.permit);
        }
        true
    }

    /// The run had a good end. `is_collected` says if the agent keeps a decision until the others of its batch are there.
    pub(super) fn end(&self, is_collected: impl Fn(&str) -> bool) {
        let is_framework = lock(&self.0.seen).is_framework;
        let held: Vec<_> = lock(&self.0.open).drain(..).collect();
        for held in held {
            let status = self.0.store.get(held.permit.approval).map(|it| it.status);
            let is_claimed = status == Some(ApprovalStatus::Claimed);
            if is_claimed && held.is_yes && is_collected(&held.occurrence) {
                if self.0.store.retain(&held.permit).is_err() {
                    self.0.store.recover(&held.permit);
                }
                continue;
            }
            // The model service took the decision and says nothing about it. An agent of another kind did the same.
            let is_delivered = match held.permit.owner {
                ApprovalOwner::Hosted => !is_claimed || !is_framework,
                ApprovalOwner::Deferred => is_claimed && !is_framework,
                _ => false,
            };
            if is_delivered {
                let response = held.response.clone();
                self.0.finish(&held, &response);
            } else {
                self.0.give_back(&held);
            }
        }
    }
}

impl Shared {
    /// Uses the permission of an approved call. A call without one is none of ours: a rule of a person approved it.
    fn start(&self, call: &ToolCall) -> Result<Option<Permit>, ToolError> {
        if !call.is_approved() {
            return Ok(None);
        }
        let permit = {
            let open = lock(&self.open);
            let held = open.iter().find(|held| held.occurrence == call.context.id);
            held.map(|held| held.permit.clone())
        };
        let Some(permit) = permit else {
            return Ok(None);
        };
        let begun = self.store.begin(&permit, permit.owner);
        // Without a permission the tool must not run, and the other calls of the batch neither.
        begun.map_err(|error| ToolError::Abort(error.into()))?;
        Ok(Some(permit))
    }

    /// Remembers that the tool asked. Another middleware or the agent can still give the call a result.
    fn pause(&self, permit: &Permit) {
        let mut open = lock(&self.open);
        let paused = open
            .iter_mut()
            .find(|held| held.permit.approval == permit.approval);
        if let Some(held) = paused {
            held.is_paused = true;
        }
    }

    /// The end of a permission without a result. The person can approve a paused call again.
    fn give_back(&self, held: &Held) {
        if !held.is_paused || self.store.pause(&held.permit).is_err() {
            self.store.recover(&held.permit);
        }
    }

    /// Before the model is called, each approved call has run. The decisions for the model service go out now.
    fn before_model(&self, context: &ChatContext) -> Result<(), Error> {
        lock(&self.seen).is_framework = true;
        let open: Vec<(Permit, String, bool)> = lock(&self.open)
            .iter()
            .map(|held| {
                let id = held.response.as_approval_response().map(|it| it.id.clone());
                let must_have_run = held.is_yes && !held.is_kept;
                (held.permit.clone(), id.unwrap_or_default(), must_have_run)
            })
            .collect();
        let is_claimed = |permit: &Permit| {
            let status = self.store.get(permit.approval).map(|it| it.status);
            status == Some(ApprovalStatus::Claimed)
        };
        // First all calls of this server: when one did not run, no other decision may be used up.
        let open = open.into_iter().filter(|(permit, ..)| is_claimed(permit));
        let open: Vec<_> = open.collect();
        if open.iter().any(|(permit, _, must_have_run)| {
            *must_have_run && permit.owner == ApprovalOwner::Local
        }) {
            lock(&self.seen).is_disabled = true;
            let text = "Function invocation is disabled; the approved tool did not run.";
            return Err(Error::new(ErrorKind::AgentInvalidRequest, text));
        }
        for (permit, response_id, _) in open {
            if permit.owner != ApprovalOwner::Hosted {
                continue;
            }
            let messages = context.request.messages.visible();
            let contents = messages.flat_map(|it| &it.contents);
            let mut sent = contents.filter_map(Content::as_approval_response);
            if sent.any(|response| response.id == response_id) {
                self.store.begin(&permit, ApprovalOwner::Hosted)?;
            }
        }
        Ok(())
    }

    /// Keeps the result. A result without a start is there when the agent decided itself.
    fn finish(&self, held: &Held, content: &Content) {
        let status = self.store.get(held.permit.approval).map(|it| it.status);
        if status == Some(ApprovalStatus::Claimed)
            && let Err(error) = self.store.begin(&held.permit, held.permit.owner)
        {
            tracing::warn!(error = %log_text(&error), "an approval did not start");
        }
        if let Err(error) = self.store.settle(&held.permit, vec![content.detached()]) {
            tracing::warn!(error = %log_text(&error), "the result of an approved call was not kept");
            self.store.recover(&held.permit);
            return;
        }
        if held.is_yes {
            let mut beside = lock(&self.beside);
            let keeper = *beside.keeper.get_or_insert(held.permit.approval);
            for result in beside.early.drain(..) {
                self.store.add_result(keeper, result);
            }
        }
    }
}
