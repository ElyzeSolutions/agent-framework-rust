//! From the answer of the tool loop to the answer of the agent, and the save after a good run.

use std::sync::{Arc, OnceLock};

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Error, Message, Raw, Result, Role,
};
use agent_framework_core::{AgentInfo, AgentStream, BoxFuture, StopToken, StreamWatch, Turn};
use agent_framework_engine::{
    HeldAnswer, HeldTurn, LoopAnswer, LoopStream, SaveGate, StoppedRun, held_run_saved,
    is_stopped_by_person, run_saved,
};

use super::each_call::Histories;
use super::record::{ToolRecord, with_last_update};
use super::stopped::{Lease, Unsaved};
use crate::{HistoryMode, Providers, RunEnd};

/// The author of a message when the agent has no name.
const UNNAMED: &str = "UnnamedAgent";

/// The name on the messages of the agent.
pub(super) fn author_of(agent: &AgentInfo) -> &str {
    agent.name.as_deref().unwrap_or(UNNAMED)
}

/// Why the run ended: with an answer, at a limit, or because it waits for somebody.
///
/// `None`: the answer does not come from a [`ChatAgent`](crate::ChatAgent) in this process, or a middleware made it.
#[must_use]
pub fn run_end(answer: &AgentResponse) -> Option<agent_framework_engine::RunEnd> {
    answer.raw.get().copied()
}

/// What happens to the stream of the loop.
pub(super) struct Finish {
    pub(super) agent: AgentInfo,
    pub(super) save: Save,
    /// The program saved each call, so no later run may continue from a response of the service.
    pub(super) hides_response_id: bool,
    pub(super) record: Option<ToolRecord>,
    /// The service sends live updates.
    pub(super) is_live: bool,
}

/// What a good run leaves behind.
pub(super) struct Save {
    pub(super) providers: Providers,
    pub(super) turn: Turn,
    /// How many messages at the start of the input are from earlier runs.
    pub(super) left: usize,
    pub(super) mode: HistoryMode,
    /// What the loop saved after each call.
    pub(super) calls: Option<Arc<Histories>>,
    pub(super) end: RunEnd,
    /// A middleware holds the saves back until it allowed the answer.
    pub(super) gate: Option<SaveGate>,
    /// The session is free again after the save.
    pub(super) lease: Lease,
    /// Gets what must stay when the run ends too early.
    pub(super) stopped: Option<StoppedRun>,
    /// The token of the run.
    pub(super) stop: StopToken,
}

impl Finish {
    /// Makes the stream of the agent. The history is saved before the reader hears of the end.
    pub(super) fn around(self, stream: LoopStream) -> AgentStream {
        let Self {
            agent,
            save,
            hides_response_id,
            record,
            is_live,
        } = self;
        let is_recorded = record.is_some();
        let from_loop = FromLoop::default();
        let slot = Arc::clone(&from_loop);
        let writer = agent.clone();
        let stream = stream.convert(
            move |update| {
                let mut update = AgentResponseUpdate::from_chat(update, writer.name.as_deref());
                update.agent_id = Some(writer.id.to_string());
                if hides_response_id {
                    update.response_id = None;
                }
                update
            },
            move |answer| {
                let mut compacted = answer.compacted_messages();
                if let Some(messages) = &mut compacted {
                    name_authors(&agent, messages);
                }
                let mut recalled = answer.recalled.clone();
                if let Some(message) = &mut recalled {
                    name_authors(&agent, std::slice::from_mut(message));
                }
                let for_history = ForHistory {
                    compacted,
                    recalled,
                };
                // Nobody else writes here.
                let _ = slot.set(for_history);
                let mut answer = answer_of(&agent, answer);
                if hides_response_id {
                    answer.response_id = None;
                }
                if let Some(record) = record {
                    record.write_to(&mut answer);
                }
                answer
            },
        );
        let stream = stream.watch(SaveAtEnd {
            save: Some(save),
            from_loop,
        });
        if is_recorded && is_live {
            with_last_update(stream)
        } else {
            stream
        }
    }
}

/// The answer of the agent. Each message of the model and of a tool names its author.
fn answer_of(agent: &AgentInfo, answer: LoopAnswer) -> AgentResponse {
    let mut response = AgentResponse::from(answer.response);
    response.agent_id = Some(agent.id.to_string());
    response.raw.append(Raw::new(answer.end));
    name_authors(agent, &mut response.messages);
    response
}

fn name_authors(agent: &AgentInfo, messages: &mut [Message]) {
    let name = author_of(agent);
    for message in messages {
        // A message that a person wrote while the agent worked stays the one of the person.
        if message.role != Role::USER && message.author_name.is_none() {
            message.author_name = Some(name.to_owned());
        }
    }
}

/// What a history gets and the caller does not.
#[derive(Clone, Default)]
struct ForHistory {
    /// The messages of the answer with the decisions of compaction.
    compacted: Option<Vec<Message>>,
    /// Calls that the history does not have, and whose results are in this run.
    recalled: Option<Message>,
}

type FromLoop = Arc<OnceLock<ForHistory>>;

struct SaveAtEnd {
    save: Option<Save>,
    from_loop: FromLoop,
}

impl StreamWatch<AgentResponseUpdate, AgentResponse> for SaveAtEnd {
    fn end(&mut self, end: Result<AgentResponse>) -> BoxFuture<'_, Result<AgentResponse>> {
        let save = self.save.take();
        let for_history = self.from_loop.get().cloned().unwrap_or_default();
        Box::pin(async move {
            match (end, save) {
                (Ok(answer), Some(save)) => save.after_run(answer, for_history).await,
                (Err(error), Some(save)) => {
                    save.after_error(&error).await;
                    Err(error)
                }
                (end, None) => end,
            }
        })
    }
}

impl Save {
    /// Keeps what a person stopped. After another error nothing is saved, so the caller can send the same input again. The session is free
    /// after it.
    async fn after_error(self, error: &Error) {
        if is_stopped_by_person(&self.stop) {
            self.after_stop(error).await;
        } else {
            self.providers.run_failed(self.turn, error).await;
        }
    }

    /// Runs the providers and saves the history.
    async fn after_run(
        self,
        mut answer: AgentResponse,
        for_history: ForHistory,
    ) -> Result<AgentResponse> {
        let Self {
            providers,
            mut turn,
            left,
            mode,
            calls,
            end,
            gate,
            lease,
            stopped,
            stop: _,
        } = self;
        let place = left.min(turn.input.len());
        turn.input.splice(place..place, for_history.recalled);
        let compacted = for_history.compacted;
        let shown = compacted.map(|messages| std::mem::replace(&mut answer.messages, messages));
        // A check sees the answer of the caller, so it knows the save by these messages.
        let held = gate.as_ref().map(|_| {
            let messages = shown.as_ref().unwrap_or(&answer.messages);
            HeldAnswer::new(messages.clone())
        });
        let (allowed, answer_of_turn) = (held.clone(), held.clone());
        let turn = Arc::new(turn.finish(answer));
        let mut saved = Arc::clone(&turn);
        // A run that still waits for other answers of a person did not call the model, so nobody saved its input.
        let is_paused = run_end(&turn.answer) == Some(agent_framework_engine::RunEnd::Paused);
        let is_unsaved = calls.is_some_and(|calls| !calls.has_saved());
        let mode = if is_paused && is_unsaved {
            HistoryMode::AtEnd
        } else {
            mode
        };
        let is_open = gate.is_none() && mode == HistoryMode::AtEnd;
        let stopped = stopped.filter(|run| is_open && (is_paused || run.keeps_each_end()));
        let unsaved = Unsaved::new(stopped, &turn);
        let waiting = held.map(|held| HeldTurn::new(Arc::clone(&turn), Some(held)));
        let held = waiting.clone();
        let turn_session = turn.session.clone();
        let work = async move {
            // The session went back to a state before this turn, so its histories do not get it.
            let is_left_out = held.as_ref().is_some_and(HeldTurn::is_left_out);
            let providers = if is_left_out {
                providers.without_session()
            } else {
                providers
            };
            if let Some(messages) = allowed.and_then(|answer| answer.changed()) {
                Arc::make_mut(&mut saved).answer.messages = messages;
            }
            // A history has these messages now, so the session need not keep their results for a next try.
            let input_saved = || {
                let context = saved.context.iter().flat_map(|(_, messages)| messages);
                let messages = context.chain(&saved.input).chain(&saved.answer.messages);
                if held.is_some() {
                    held_run_saved(&saved.session, messages)
                } else {
                    run_saved(&saved.session, messages)
                }
            };
            providers.after_run(&saved, mode, end, &input_saved).await?;
            if is_left_out {
                input_saved()?;
            }
            run_saved(&saved.session, [])
        };
        let done = match (gate, waiting, answer_of_turn) {
            (Some(gate), Some(turn), _) if mode == HistoryMode::AtEnd => {
                gate.save_turn(turn, work).await
            }
            // The loop gave the messages to the histories.
            (Some(gate), _, Some(answer)) => gate.save_end(turn_session, answer, work).await,
            _ => work.await,
        };
        unsaved.end();
        done?;
        // Also when the saves still wait: the middleware that holds them can start the run again.
        drop(lease);
        let mut answer =
            Arc::try_unwrap(turn).map_or_else(|turn| turn.answer.clone(), |turn| turn.answer);
        if let Some(messages) = shown {
            answer.messages = messages;
        }
        Ok(answer)
    }
}
