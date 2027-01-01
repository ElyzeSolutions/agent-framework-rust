//! One turn: one request and one answer.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{AgentResponse, ErrorKind, Message, Result};
use agent_framework_core::{RunObserver, Session};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use super::commit::{Arrived, Finished, Turn};
use super::failure::{WRONG_FORM, code, failed};
use super::guard::Progress;
use super::notes::scope;
use super::old::Opened;
use super::run::{Work, heard};
use super::{HistoryMode, PAUSE, Settings, cleanup, replace, session};
use crate::history::{fill, load, mark_inputs};
use crate::invalid;
use crate::journal::{Claim, JournalObserver, Left, TurnJournal, TurnKey};
use crate::live::{LiveTurn, TurnInfo};
use crate::request::DurableRunRequest;
use crate::retention::{End, Watch};
use crate::state::{SessionState, StoredResponse, is_readable};
use crate::worker::{EntityCall, EntityReply, Fault};

/// A second delivery looks this often whether the first worker is done.
const LOOK: Duration = Duration::from_millis(500);

const TOO_OLD: &str = "This request is older than the turns that the agent remembers. It can have run before, so it does not run now. \
                       Send it again with a new id and a new time.";

/// A tool or a caller can give such a value, and the model can write one.
const TOO_DEEP: &str = "A message of this turn has JSON that is nested too deep to be saved.";

/// The parts of a turn that stay the same while it runs.
struct Open<'a> {
    call: &'a EntityCall,
    request: &'a DurableRunRequest,
    /// The state before the turn.
    state: &'a SessionState,
    input: Vec<Message>,
    session_id: String,
    /// Where the notes are.
    scope: String,
}

impl Open<'_> {
    /// The address of the turn, for the readers. They do not know how many conversations the entity had.
    fn key(&self) -> TurnKey {
        let entity = self.call.entity.to_string();
        TurnKey::new(entity, self.request.correlation_id.as_str())
    }

    /// The address of the notes about the turn.
    fn notes(&self) -> TurnKey {
        TurnKey::new(self.scope.as_str(), self.request.correlation_id.as_str())
    }
}

impl Settings {
    pub(super) async fn turn(&self, call: EntityCall) -> Result<EntityReply, Fault> {
        let own = call.entity.to_string();
        let Opened {
            state: old,
            is_upgraded,
        } = self.open(&call)?;
        let session_id = session::source_id(&old, &own)?;
        let request = read(call.input.clone().unwrap_or_default())?;
        let id = request.correlation_id.as_str();
        let scope = scope(&own, old.generation()?);
        if call.is_saved {
            self.forget_saved(&scope, &old).await;
        }
        self.tidy_notes();
        if let Some(answer) = old.response(id, self.now())? {
            let result = Some(reply(&old, id, &answer)?);
            if is_upgraded {
                return Ok(replace(old, result));
            }
            return Ok(EntityReply {
                result,
                ..EntityReply::default()
            });
        }
        cleanup::check_notes(&old, &own)?;
        let mut state = old.clone();
        state.expire(self.now())?;
        state.forget_proofs(&self.proofs, self.now())?;
        let new = state.new_messages(&request)?;
        let open = Open {
            input: new.messages()?,
            call: &call,
            request: &request,
            state: &state,
            session_id,
            scope,
        };
        let end = if state.is_before_proofs(request.created_at)? {
            self.ended_without_answer(id, "RequestTooOld", TOO_OLD)?
        } else {
            self.finish_turn(&open).await?
        };
        let turn = Turn {
            request: &request,
            new: &new,
        };
        let now = self.now();
        let before = state.clone();
        self.commit(&mut state, turn, &end, now)?;
        if !is_readable(state.json()) {
            // The turn ran, so it needs an end. Only its messages cannot stay.
            let end = self.ended_without_answer(id, "InvalidValue", TOO_DEEP)?;
            state = before;
            self.commit(&mut state, turn, &end, now)?;
            if !is_readable(state.json()) {
                return Err(invalid(TOO_DEEP).into());
            }
        }
        let end = self.move_end(&mut state, &call, now)?;
        let check = self.plan_cleanup(&mut state, &call, now)?;
        self.fit(&mut state, &old, id, now)?;
        let answer = state.response(id, now)?;
        let answer = answer.ok_or_else(|| {
            invalid("A staged completion must have an authoritative delivery result.")
        })?;
        let result = reply(&state, id, &answer)?;
        let mut reply = replace(state, Some(result));
        reply.signals.extend(end.into_iter().chain(check));
        Ok(reply)
    }

    /// Makes the state small enough. This is the last change, so the size is the one that the scheduler gets.
    fn fit(
        &self,
        state: &mut SessionState,
        old: &SessionState,
        id: &str,
        now: DateTime<Utc>,
    ) -> Result<()> {
        let mut watch = Watch::new(self.telemetry());
        let limit = self.state_limit;
        let fits = (self.retention).enforce_watched(&mut watch, state, limit, Some(id), now);
        let (end, result) = match fits.map(|_| state.check_follows(old, now)) {
            Err(error) => (End::TooLarge, Err(error)),
            Ok(Err(error)) => (End::Refused, Err(error)),
            Ok(Ok(())) => (End::Given, Ok(())),
        };
        watch.end(end);
        result
    }

    /// Runs the agent, or takes what an earlier worker left.
    async fn finish_turn(&self, open: &Open<'_>) -> Result<Finished, Fault> {
        let ending = &open.call.ending;
        let Some(journal) = &self.journal else {
            return tokio::select! {
                biased;
                // A run that is done must not lose against a stop.
                end = self.run_agent(open, None, None) => end,
                _ = ending.stopped() => Err(Fault::Redeliver),
            };
        };
        let key = open.notes();
        self.has_notes(&key);
        loop {
            let until = match journal.claim(&key).await {
                Ok(Claim::Ours(turn)) => return self.run_noted(open, turn).await,
                Ok(Claim::Finished(end)) => {
                    return match Finished::from_json(end) {
                        Some(end) => Ok(end),
                        None => Ok(self.unknown(open)?),
                    };
                }
                Ok(Claim::Lost(reason)) => {
                    // Safe in a log: `reason` is an enum of the journal without any text.
                    tracing::error!(?reason, "a durable turn cannot go on");
                    return Ok(self.unknown(open)?);
                }
                Ok(Claim::Busy(until)) => until,
                Err(error) => {
                    // Without its notes nobody knows whether the turn ran, so it must not start.
                    tracing::warn!(kind = ?error.kind(), "the notes about a durable turn cannot be read");
                    let _is_ending = tokio::time::timeout(PAUSE, ending.stopped()).await;
                    return Err(Fault::Redeliver);
                }
            };
            let rest = until.duration_since(self.clock.wall()).unwrap_or_default();
            let pause = rest.clamp(Duration::from_millis(10), LOOK);
            if tokio::time::timeout(pause, ending.stopped()).await.is_ok() {
                return Err(Fault::Redeliver);
            }
        }
    }

    /// Runs the agent with notes. Another worker can go on from each of them.
    async fn run_noted(&self, open: &Open<'_>, turn: Arc<TurnJournal>) -> Result<Finished, Fault> {
        let Ok(left) = turn.left().await else {
            return Ok(self.unknown(open)?);
        };
        let end = tokio::select! {
            biased;
            // A run that is done must not lose against a stop.
            end = self.run_agent(open, Some(&turn), left) => end?,
            _ = open.call.ending.stopped() => {
                if let Err(error) = turn.give_back().await {
                    tracing::warn!(kind = ?error.kind(), "a durable turn was not given back");
                }
                return Err(Fault::Redeliver);
            }
            error = turn.keep_alive() => {
                tracing::warn!(kind = ?error.kind(), "a durable turn belongs to another worker now");
                return Err(Fault::Redeliver);
            }
        };
        if let Err(error) = turn.finish(end.to_json()?).await {
            tracing::warn!(kind = ?error.kind(), "the end of a durable turn was not noted");
            if error.kind() == ErrorKind::Cancelled {
                return Err(Fault::Redeliver);
            }
            // Only the note is missing. The state gets the turn in a moment, and that is as good.
        }
        Ok(end)
    }

    /// The end of a turn that ran before, and nobody knows how far. The conversation stays as it was.
    fn unknown(&self, open: &Open<'_>) -> Result<Finished> {
        let text = "The program stopped in the middle of this turn, and it cannot say how far the turn came. It does not start again, because a tool can have had its effect.";
        self.ended_without_answer(&open.request.correlation_id, "TurnLost", text)
    }

    fn ended_without_answer(&self, id: &str, code: &str, text: &str) -> Result<Finished> {
        let now = self.now();
        let answer = failed(code, text, id, now);
        let answer = StoredResponse::new(&answer, None)?;
        Ok(Finished::new(
            answer,
            now,
            None,
            false,
            Arrived::Some(BTreeSet::new()),
        ))
    }

    async fn run_agent(
        &self,
        open: &Open<'_>,
        journal: Option<&Arc<TurnJournal>>,
        left: Option<Left>,
    ) -> Result<Finished, Fault> {
        let has_input = left.as_ref().is_some_and(|left| left.has_input);
        let sent = Arrived::before(left.as_ref());
        let input = if has_input {
            Vec::new()
        } else {
            self.input(open)?
        };
        let session = match left {
            Some(left) => left.session,
            None => self.open_session(open)?,
        };
        let info = TurnInfo {
            agent_name: self.name.clone(),
            correlation_id: open.request.correlation_id.clone(),
            session_id: open.call.entity.key().to_owned(),
            request_message: open.request.message.clone(),
        };
        if let Some(listener) = &self.listener {
            let attempt = match journal {
                Some(journal) => journal.attempt().await,
                None => 1,
            };
            heard(listener.started(&info, attempt).await);
        }
        let notes = std::sync::Mutex::new(None);
        let observer = |progress: Arc<Progress>| -> Arc<dyn RunObserver> {
            let Some(journal) = journal else {
                return progress;
            };
            let inputs = Arc::clone(&progress);
            let observer =
                JournalObserver::new(Arc::clone(journal), session.clone(), Some(progress))
                    .with_arrived(Arc::new(move |id| inputs.arrived_until(id)));
            let observer = Arc::new(observer);
            let mut notes = notes
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *notes = Some(Arc::clone(&observer));
            observer
        };
        let live = match &self.live {
            Some(live) => {
                let order = match journal {
                    Some(journal) => journal.starts().await,
                    // Without notes only the clock knows which worker is the later one.
                    None => u64::try_from(self.now().timestamp_millis()).unwrap_or_default(),
                };
                Some(LiveTurn::open(Arc::clone(live), open.key(), order).await)
            }
            None => None,
        };
        let mut work = Work {
            settings: self,
            request: open.request,
            input,
            session: session.clone(),
            saved_session: open.state.session(),
            info,
            live,
            observer: &observer,
        };
        let ended = work.run().await;
        let notes = notes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if ended.result.is_err() && notes.is_some_and(|notes| notes.is_broken()) {
            tracing::warn!("a durable turn stopped because its notes cannot be written");
            tokio::time::sleep(PAUSE).await;
            return Err(Fault::Redeliver);
        }
        let now = self.now();
        let id = open.request.correlation_id.as_str();
        let (answer, has_answer) = match ended.result {
            Ok(answer) => (stored(&work, &answer), true),
            Err(error) => {
                let code = code(&error);
                tracing::error!(kind = code, turn = id, "a durable agent failed");
                (
                    Err(Box::new(failed(&code, error.message(), id, now))),
                    false,
                )
            }
        };
        let answer = match answer {
            Ok(answer) => answer,
            Err(failed) => StoredResponse::new(&failed, None)?,
        };
        if let Some(live) = work.live.take() {
            live.end(answer.digest()).await;
        }
        Ok(Finished::new(
            answer,
            now,
            Some(session),
            has_answer,
            sent.and(ended.arrived),
        ))
    }

    /// The messages for the agent. An agent without memory gets the whole conversation.
    fn input(&self, open: &Open<'_>) -> Result<Vec<Message>> {
        let mut new = open.input.clone();
        mark_inputs(&mut new);
        if self.history != HistoryMode::Replay {
            return Ok(new);
        }
        let old = load(open.state)?.into_iter().filter(is_visible);
        Ok(old.chain(new).collect())
    }

    /// The session with the conversation in the place where the agent looks for it.
    fn open_session(&self, open: &Open<'_>) -> Result<Session> {
        match &self.history {
            HistoryMode::Session(key) => {
                let session = session::restore(open.state, &open.session_id)?;
                fill(&session, key, &load(open.state)?)?;
                Ok(session)
            }
            // It is only for the notes about this turn.
            HistoryMode::Replay => Ok(Session::with_id(open.session_id.as_str())),
        }
    }
}

fn is_visible(message: &Message) -> bool {
    message.additional_properties.get("_excluded") != Some(&Value::Bool(true))
}

/// Python can send the request as a text, too.
fn read(input: Value) -> Result<DurableRunRequest> {
    match input {
        Value::String(text) => {
            let input = serde_json::from_str(&text);
            DurableRunRequest::from_json(
                input.map_err(|_| invalid("RunRequest is not valid JSON."))?,
            )
        }
        other => DurableRunRequest::from_json(other),
    }
}

/// The answer in the saved form, or the failed answer in its place.
fn stored(work: &Work<'_>, answer: &AgentResponse) -> Result<StoredResponse, Box<AgentResponse>> {
    let id = work.request.correlation_id.as_str();
    let now = work.settings.now();
    let value = work
        .value(answer)
        .map_err(|_| Box::new(failed("InvalidValue", WRONG_FORM, id, now)))?;
    let stored = StoredResponse::new(answer, value).and_then(|stored| {
        // An answer that cannot be read back is as good as none.
        stored.response().map(|_| stored)
    });
    stored.map_err(|error| Box::new(failed(&code(&error), error.message(), id, now)))
}

/// The answer for a caller that waits, in the JSON of the framework.
fn reply(state: &SessionState, id: &str, answer: &AgentResponse) -> Result<Value> {
    let mut json = serde_json::to_value(answer)?;
    let stored = state.result(id)?;
    if let Some(value) = stored.as_ref().and_then(StoredResponse::value)
        && let Some(json) = json.as_object_mut()
    {
        json.insert("value".to_owned(), json!(value));
    }
    Ok(json)
}
