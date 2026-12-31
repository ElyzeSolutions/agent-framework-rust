//! From the answer of the tool loop to the answer of the agent, and the save after a good run.

use std::sync::Arc;

use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Raw, Result, Role};
use agent_framework_core::{AgentInfo, AgentStream, BoxFuture, RunLease, StreamWatch, Turn};
use agent_framework_engine::{LoopAnswer, LoopStream, SaveGate, run_saved};

use super::each_call::Histories;
use super::record::{ToolRecord, with_last_update};
use crate::{HistoryMode, Providers, RunEnd};

/// The author of a message when the agent has no name.
const UNNAMED: &str = "UnnamedAgent";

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
    pub(super) mode: HistoryMode,
    /// What the loop saved after each call.
    pub(super) calls: Option<Arc<Histories>>,
    pub(super) end: RunEnd,
    /// A middleware holds the saves back until it allowed the answer.
    pub(super) gate: Option<SaveGate>,
    /// The session is free again after the save.
    pub(super) lease: Option<RunLease>,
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
        let stream = stream.watch(SaveAtEnd(Some(save)));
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
    let name = agent.name.as_deref().unwrap_or(UNNAMED);
    for message in &mut response.messages {
        // A message that a person wrote while the agent worked stays the one of the person.
        if message.role != Role::USER && message.author_name.is_none() {
            message.author_name = Some(name.to_owned());
        }
    }
    response
}

struct SaveAtEnd(Option<Save>);

impl StreamWatch<AgentResponseUpdate, AgentResponse> for SaveAtEnd {
    fn end(&mut self, end: Result<AgentResponse>) -> BoxFuture<'_, Result<AgentResponse>> {
        let save = self.0.take();
        Box::pin(async move {
            match (end, save) {
                (Ok(answer), Some(save)) => save.after_run(answer).await,
                // After an error nothing is saved, so the caller can send the same input again. The session is free now.
                (end, _) => end,
            }
        })
    }
}

impl Save {
    /// Runs the providers and saves the history.
    async fn after_run(self, answer: AgentResponse) -> Result<AgentResponse> {
        let Self {
            providers,
            turn,
            mode,
            calls,
            end,
            gate,
            lease,
        } = self;
        let turn = Arc::new(turn.finish(answer));
        let saved = Arc::clone(&turn);
        let work = async move {
            // A history has these messages now, so the session need not keep their results for a next try.
            let input_saved = || {
                let context = saved.context.iter().flat_map(|(_, messages)| messages);
                let messages = context.chain(&saved.input).chain(&saved.answer.messages);
                run_saved(&saved.session, messages)
            };
            // A run that still waits for other answers of a person did not call the model, so nobody saved its input.
            let is_paused = run_end(&saved.answer) == Some(agent_framework_engine::RunEnd::Paused);
            let is_unsaved = calls.is_some_and(|calls| !calls.has_saved());
            let mode = if is_paused && is_unsaved {
                HistoryMode::AtEnd
            } else {
                mode
            };
            providers.after_run(&saved, mode, end, &input_saved).await?;
            run_saved(&saved.session, [])
        };
        match gate {
            Some(gate) => gate.save(work).await?,
            None => work.await?,
        }
        // Also when the saves still wait: the middleware that holds them can start the run again.
        drop(lease);
        Ok(Arc::try_unwrap(turn).map_or_else(|turn| turn.answer.clone(), |turn| turn.answer))
    }
}
