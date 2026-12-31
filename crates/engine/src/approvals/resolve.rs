//! The answers in the input of a run: compare them with the session, run what they allow, and give the results to the model.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use agent_framework_core::transcript::Origin;
use agent_framework_core::types::{ChatResponse, Content, ContentKind, Message, Result, Role};
use agent_framework_core::{Session, keys};

use super::Start;
use super::correlate::{Correlation, Place, correlate};
use super::decide::{Decision, decide};
use super::mixed::{Answer, is_same};
use super::rewrite::{Rewrite, at, parts};
use super::state::{Approvals, CallRef, ItemKind, call_in, look};
use super::store::keep_input;
use crate::RunEnd;
use crate::contents::is_hosted_approval;
use crate::drive::Out;
use crate::fold::update;
use crate::run::Run;

/// The most characters of an id of the caller in the log.
const LOGGED_ID: usize = 100;

impl Run {
    /// Before the first model call: answers of a person and results of the caller.
    ///
    /// # Errors
    ///
    /// The answers contradict each other, the record in the session is damaged, or the run stopped while a call ran.
    pub(crate) async fn resolve_input(&mut self, out: &Out) -> Result<Start> {
        let Some(session) = self.approval_session().cloned() else {
            self.refuse_all()?;
            return Ok(Start::Go);
        };
        let Some((decision, rewrite)) = self.compare(&session)? else {
            return Ok(Start::Go);
        };
        if let Some(requests) = decision.waiting {
            return self.wait_for_rest(requests, out).await.map(Start::End);
        }
        if decision.units.is_empty() {
            rewrite.apply(&mut self.conversation);
            return Ok(Start::Go);
        }
        self.run_decided(&session, decision, rewrite, out).await
    }

    /// Compares the input with the record. `None`: there is nothing to do.
    fn compare(&self, session: &Session) -> Result<Option<(Decision, Rewrite)>> {
        let entries = self.conversation.entries();
        let record = look(session, Approvals::clone)?;
        let has_answer =
            parts(entries).any(|(_, _, content)| content.as_approval_response().is_some());
        if record.is_empty() && !has_answer {
            return Ok(None);
        }
        let messages: Vec<Arc<Message>> = entries
            .iter()
            .map(|entry| Arc::clone(&entry.message))
            .collect();
        let found = correlate(messages.iter().map(AsRef::as_ref));
        let answers = self.answers(&record, &found);
        // Only an input that changes something may change the session: the program saves it after each change.
        let mut next = record.clone();
        // Without it, a history of the program gets the input of this run.
        let has_service = self.service_conversation().is_some();
        let decide = |record: &mut Approvals| -> Result<Decision> {
            let decision = decide(record, &answers)?;
            if decision.waiting.is_some() && has_service {
                keep_input(record, entries, &decision.used);
            }
            Ok(decision)
        };
        let mut decision = decide(&mut next)?;
        if next != record {
            decision = session.update(keys::APPROVALS, decide)??;
        }
        let mut last_results = HashMap::new();
        for call in &found.occurrences {
            let last = call.results.iter().max();
            last_results.extend(call.responses.iter().map(|place| (*place, last)));
        }
        for refused in &decision.refused {
            let last = last_results.get(&refused.place).copied().flatten();
            let is_answered = last.is_some_and(|result| *result > refused.place);
            if refused.has_request || !is_answered {
                warn_refused(&refused.id, refused.has_request);
            }
        }
        let rewrite = Rewrite::of(&decision, entries, &found);
        Ok(Some((decision, rewrite)))
    }

    /// The parts of the input that can be answers. A history and a provider of context cannot answer.
    fn answers<'a>(&'a self, record: &Approvals, found: &Correlation<'_>) -> Vec<Answer<'a>> {
        let items = record.pause.iter().flat_map(|pause| &pause.items);
        let items = items.filter_map(|item| Some((item.kind, item.request.as_ref()?)));
        let calls: Vec<(ItemKind, CallRef)> = items
            .map(|(kind, request)| (kind, CallRef::of(call_in(request).unwrap_or(request))))
            .collect();
        // No call of the batch has run. So a result behind its approval can only be one of the host with the same `call_id`.
        let ids: HashSet<&str> = calls
            .iter()
            .filter_map(|(_, call)| call.id.as_deref())
            .collect();
        let hosts = calls.iter().filter(|(kind, _)| *kind == ItemKind::Host);
        // A result before the call that waits is the result of an older call.
        let shown = hosts.map(|(_, call)| call).filter(|call| {
            call.id
                .as_deref()
                .is_some_and(|id| found.with_id(id).is_some())
        });
        let shown: HashSet<&str> = shown.filter_map(|call| call.call_id.as_deref()).collect();
        let entries = self.conversation.entries();
        let mut owners = HashMap::new();
        for call in &found.occurrences {
            let first = call.results.first();
            let first = first.and_then(|place| Some((*place, at(entries, *place)?.1)));
            let mut calls = call.calls.iter().filter_map(|place| at(entries, *place));
            let is_in_input = calls.any(|(entry, _)| entry.origin == Origin::Input);
            // The call has a result already. The caller can send both again. Without the call, or with another text, the second result
            // is for the call that waits.
            let is_second = |place: Place| {
                let (first, known) = first?;
                let (_, content) = at(entries, place)?;
                (place != first).then(|| !is_in_input || !is_same(known, content))
            };
            let owned = call.results.iter();
            owners.extend(owned.map(|place| (*place, (call.id, is_second(*place) == Some(true)))));
        }
        let input = parts(entries).filter(|(_, entry, _)| entry.origin == Origin::Input);
        input
            .filter_map(|(place, _, content)| {
                let can_be_new = match &content.kind {
                    ContentKind::ApprovalResponse(answer)
                        if found.is_outdated(place, &answer.id) =>
                    {
                        return None;
                    }
                    ContentKind::ApprovalResponse(_) | ContentKind::ComputerResult(_) => true,
                    ContentKind::FunctionResult(result) => {
                        let is_shown = shown.contains(result.call_id.as_str());
                        match owners.get(&place) {
                            Some((owner, is_second)) => {
                                owner.is_none_or(|id| ids.contains(id)) || *is_second && !is_shown
                            }
                            None => !is_shown,
                        }
                    }
                    _ => return None,
                };
                Some(Answer {
                    place,
                    content,
                    can_be_new,
                })
            })
            .collect()
    }

    /// Something of the batch is missing. The caller gets the open requests again, the model gets nothing.
    async fn wait_for_rest(&mut self, requests: Vec<Content>, out: &Out) -> Result<RunEnd> {
        let mut response = ChatResponse::default();
        if !requests.is_empty() {
            response
                .messages
                .push(Message::new(Role::ASSISTANT, requests.clone()));
        }
        self.accept_last(response);
        self.announce_session().await?;
        if !requests.is_empty() {
            self.show(update(Role::ASSISTANT, requests), out).await;
        }
        Ok(RunEnd::Paused)
    }

    /// Without a session that holds the requests, no answer of the caller can start a call.
    ///
    /// # Errors
    ///
    /// The conversation has a batch for a person and for the host, and an answer is missing.
    fn refuse_all(&mut self) -> Result<()> {
        let entries = self.conversation.entries();
        let has_approval = parts(entries).any(|(_, _, content)| {
            content.as_approval_request().is_some() || content.as_approval_response().is_some()
        });
        if !has_approval {
            return Ok(());
        }
        let found = correlate(entries.iter().map(|entry| &*entry.message));
        let mut drops = HashSet::new();
        let mut has_open = false;
        for call in &found.occurrences {
            for place in &call.responses {
                let content = entries
                    .get(place.0)
                    .and_then(|entry| entry.message.contents.get(place.1));
                if content.is_some_and(|content| !is_hosted_approval(content)) {
                    has_open |= !call.is_closed;
                    drops.insert(*place);
                }
            }
        }
        if has_open {
            tracing::warn!(
                "Ignored one or more local tool-approval responses because this run has no session of the caller that holds the matching approval request. Give the session of the run that asked to the run that answers."
            );
        }
        super::stateless::check_batches(entries, &found)?;
        let rewrite = Rewrite {
            drops,
            ..Rewrite::default()
        };
        rewrite.apply(&mut self.conversation);
        Ok(())
    }
}

fn warn_refused(id: &str, has_request: bool) {
    // The caller wrote the id. A long one must not fill the log, and a line end in it must not look like a line of the log.
    let id: String = id.chars().take(LOGGED_ID).collect();
    let outcome = if has_request {
        "the pending request was retained for retry"
    } else {
        "no pending approval request remains for it, because it was already answered or this session never issued it"
    };
    tracing::warn!(
        "Ignored an approval response with id {id:?} because it did not match the active approval occurrence identity; {outcome}."
    );
}
