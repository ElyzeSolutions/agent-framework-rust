//! An agent that leads a group chat.

use std::fmt::Write as _;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::types::{Error, ErrorKind, Message, Result};
use agent_framework_core::{Agent, BoxFuture, RunRequest, Session, share};
use agent_framework_workflows::{AgentExecutor, BoxError, Context};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tracing::warn;

use super::manager::{GroupChatDecision, GroupChatManager, GroupChatState};
use super::output::AgentOrchestrationOutput;

/// Lets an agent choose the next speaker and the end of a group chat.
///
/// The agent gets each message of the conversation one time, and remembers them in its own session. It answers with an
/// [`AgentOrchestrationOutput`]. Its thoughts are not a part of the conversation, and the participants never see them.
pub struct AgentManager {
    agent: Arc<dyn Agent>,
    retries: usize,
    memory: Mutex<Memory>,
}

/// What a checkpoint keeps.
#[derive(Clone, Serialize, Deserialize)]
struct Memory {
    session: Session,
    /// How many messages of the conversation the agent has.
    seen: usize,
}

/// Why there is no decision.
enum Failure {
    /// The agent did not answer.
    Run(Error),
    /// The answer has a mistake that the agent can correct.
    Answer(Error),
}

impl AgentManager {
    /// Starts with the agent. The orchestrator has the id that an executor for the agent has.
    #[must_use]
    pub fn new(agent: impl Agent + 'static) -> Self {
        Self {
            agent: share(agent, |it| it),
            retries: 0,
            memory: Mutex::new(Memory {
                session: Session::new(),
                seen: 0,
            }),
        }
    }

    /// How often the agent can try again, when it fails or its answer has a mistake. The default is 0.
    #[must_use]
    pub const fn retries(mut self, retries: usize) -> Self {
        self.retries = retries;
        self
    }

    /// The session of the agent. Without one, there is a new session.
    #[must_use]
    pub fn session(self, session: &Session) -> Self {
        self.lock().session = session.clone();
        self
    }

    fn lock(&self) -> MutexGuard<'_, Memory> {
        self.memory.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn ask(
        &self,
        input: Vec<Message>,
        state: &GroupChatState,
        ctx: &Context,
    ) -> Result<GroupChatDecision, Failure> {
        let mut request = RunRequest::new(input);
        request.session = Some(self.lock().session.clone());
        request.options.response_format = Some(AgentOrchestrationOutput::format());
        request.values = ctx.values().map_err(Failure::Run)?;
        let answer = self.agent.respond(request).finish().await;
        let answer = answer.map_err(Failure::Run)?;
        if answer.user_input_requests().next().is_some() {
            let text = "The agent that leads the group chat asks a person or the host. Only participants can do it.";
            return Err(Failure::Run(Error::new(ErrorKind::Agent, text)));
        }
        let output = AgentOrchestrationOutput::read(&answer).map_err(Failure::Answer)?;
        decide(output, state).map_err(Failure::Answer)
    }
}

impl GroupChatManager for AgentManager {
    fn next<'a>(
        &'a self,
        state: GroupChatState,
        ctx: &'a Context,
    ) -> BoxFuture<'a, Result<GroupChatDecision, BoxError>> {
        Box::pin(async move {
            let seen = self.lock().seen;
            let mut input: Vec<_> = state.conversation.iter().skip(seen).cloned().collect();
            input.push(Message::user(instruction(&state)));
            let mut left = self.retries;
            loop {
                let failure = match self.ask(input.clone(), &state, ctx).await {
                    Ok(decision) => {
                        self.lock().seen = state.conversation.len();
                        return Ok(decision);
                    }
                    Err(failure) => failure,
                };
                let (Failure::Run(error) | Failure::Answer(error)) = &failure;
                if left == 0 {
                    return Err(error.clone().into());
                }
                left -= 1;
                // Safe in a log: `left` is a number.
                warn!(kind = ?error.kind(), left, "the agent that leads the group chat tries again");
                // After a failure of the service, the session has nothing of this turn, so the same input goes again.
                if let Failure::Answer(error) = failure {
                    let text = format!(
                        "Your input could not be parsed due to an error: {error}. Please try again."
                    );
                    input = vec![Message::user(text)];
                }
            }
        })
    }

    fn id(&self) -> Option<Arc<str>> {
        Some(AgentExecutor::id_of(&*self.agent))
    }

    fn agents(&self) -> Vec<Arc<dyn Agent>> {
        vec![Arc::clone(&self.agent)]
    }

    fn save(&self) -> Result<Value> {
        Ok(serde_json::to_value(&*self.lock())?)
    }

    fn restore(&self, state: Value) -> Result<()> {
        if !state.is_null() {
            *self.lock() = serde_json::from_value(state)?;
        }
        Ok(())
    }
}

fn instruction(state: &GroupChatState) -> String {
    let mut text = String::from(
        "Decide what to do next. Respond with a JSON object of the following format:\n\
         {\n  \
         \"terminate\": <true|false>,\n  \
         \"reason\": \"<explanation for the decision>\",\n  \
         \"next_speaker\": \"<name of the next participant to speak (if not terminating)>\",\n  \
         \"final_message\": \"<optional final message if terminating>\"\n\
         }\n\
         If not terminating, here are the valid participant names (case-sensitive) and their descriptions:",
    );
    for member in state.participants.iter() {
        let _ = write!(text, "\n{}: {}", member.name, member.description);
    }
    text
}

fn decide(output: AgentOrchestrationOutput, state: &GroupChatState) -> Result<GroupChatDecision> {
    let wrong = |text: String| Err(Error::new(ErrorKind::InvalidValue, text));
    if output.terminate {
        let message = output.final_message.filter(|text| !text.is_empty());
        let usual = "The conversation has been terminated by the agent.";
        return Ok(GroupChatDecision::end(
            message.unwrap_or_else(|| usual.to_owned()),
        ));
    }
    let Some(name) = output.next_speaker.filter(|name| !name.is_empty()) else {
        let text = "next_speaker must be provided if not terminating the conversation.";
        return wrong(text.to_owned());
    };
    let mut members = state.participants.iter().map(|one| one.name.as_str());
    if members.any(|member| member == name) {
        return Ok(GroupChatDecision::speak(name));
    }
    let names: Vec<_> = state.participants.iter().map(|one| &*one.name).collect();
    wrong(format!(
        "Orchestrator agent selected unknown participant '{name}'. Valid participants: {}.",
        names.join(", ")
    ))
}

impl std::fmt::Debug for AgentManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentManager")
            .field("agent", self.agent.info())
            .field("retries", &self.retries)
            .finish_non_exhaustive()
    }
}
