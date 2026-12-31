//! From the answer of the tool loop to the answer of the agent, and the save after a good run.

use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Raw, Result, Role};
use agent_framework_core::{AgentInfo, AgentStream, BoxFuture, RunLease, StreamWatch, Turn};
use agent_framework_engine::{LoopAnswer, LoopStream};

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
    agent: AgentInfo,
    save: Save,
}

/// What a good run leaves behind.
pub(super) struct Save {
    pub(super) providers: Providers,
    pub(super) turn: Turn,
    pub(super) mode: HistoryMode,
    pub(super) end: RunEnd,
    /// The session is free again after the save.
    pub(super) lease: Option<RunLease>,
}

impl Finish {
    pub(super) fn new(agent: AgentInfo, save: Save) -> Self {
        Self { agent, save }
    }

    /// Makes the stream of the agent. The history is saved before the reader hears of the end.
    pub(super) fn around(self, stream: LoopStream) -> AgentStream {
        let Self { agent, save } = self;
        let writer = agent.clone();
        let stream = stream.convert(
            move |update| {
                let mut update = AgentResponseUpdate::from_chat(update, writer.name.as_deref());
                update.agent_id = Some(writer.id.to_string());
                update
            },
            move |answer| answer_of(&agent, answer),
        );
        stream.watch(SaveAtEnd(Some(save)))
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
        let turn = self.turn.finish(answer);
        self.providers
            .after_run(&turn, self.mode, self.end, &|| Ok(()))
            .await?;
        drop(self.lease);
        Ok(turn.answer)
    }
}
