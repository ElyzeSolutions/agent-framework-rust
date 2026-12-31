//! One agent of a team with handoffs.

use std::collections::HashSet;
use std::sync::Arc;

use agent_framework_core::Agent;
use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Error, Message, Result};
use agent_framework_workflows::{AgentExecutor, AgentHost, BoxError, Context, Executor, Memory};
use serde::{Deserialize, Serialize};
use tracing::warn;

use super::share::share;
use super::tool::{Called, requested};
use super::types::{
    HANDOFF_SENT, HandoffAgentUserRequest, HandoffSentEvent, Heard, SharedToolCalls, YourTurn,
};
use crate::conversation::{Termination, clean_conversation, from_person};

type TalkContext = Context<(Heard, YourTurn), (AgentResponse, AgentResponseUpdate)>;

/// What an agent of the team remembers.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct Talk {
    /// What all agents know: the messages of the person and the texts of the agents.
    #[serde(with = "crate::conversation::shared")]
    conversation: Arc<Vec<Message>>,
    /// The messages that this agent has not got yet. They are in the conversation, except for the result of its handoff.
    waiting: Vec<Message>,
    /// The prompts without a person in this turn.
    prompts: usize,
    /// The handoffs since the last message of a person.
    handoffs: usize,
    /// The calls for a handoff that ran, and whose result nobody has read yet.
    pub(super) called: Vec<Called>,
}

impl Talk {
    fn add(&mut self, messages: &[Message]) {
        if !messages.is_empty() {
            Arc::make_mut(&mut self.conversation).extend_from_slice(messages);
        }
    }
}

/// The rules of the team, and the ones of this agent.
pub(super) struct Rules {
    pub(super) id: Arc<str>,
    /// The agent that gets each answer of a person. Without one, it is the agent that asked.
    pub(super) answers_go_to: Option<Arc<str>>,
    pub(super) termination: Termination,
    pub(super) prompt: String,
    pub(super) max_prompts: usize,
    pub(super) max_handoffs: Option<usize>,
    pub(super) shared_calls: SharedToolCalls,
    pub(super) handoff_tools: HashSet<String>,
    pub(super) memory: Memory<Talk>,
}

impl Rules {
    pub(super) fn executor(self, agent: Arc<dyn Agent>) -> Result<Executor> {
        let memory = self.memory.clone();
        let rules = Arc::new(self);
        let turn = Arc::clone(&rules);
        let executor =
            AgentExecutor::new(agent)
                .id(Arc::clone(&rules.id))
                .on_turn(move |host, ctx| {
                    let rules = Arc::clone(&turn);
                    async move { rules.take_turn(&host, &ctx.cast()).await }
                });
        let (build, host) = executor.parts()?;
        let (heard, given) = (memory.clone(), memory.clone());
        let next = host.clone();
        let forgetful = memory.clone();
        build
            .on_forget(move || forgetful.set(Talk::default()))
            .keep("handoff", &memory)
            .on(move |message: Heard, _: TalkContext| {
                heard.with(|talk| {
                    talk.add(&message.messages);
                    talk.waiting.extend(message.messages);
                });
                std::future::ready(Ok(()))
            })
            .on(move |turn: YourTurn, ctx: TalkContext| {
                let host = next.clone();
                given.with(|talk| talk.handoffs = turn.handoffs);
                async move { Ok(host.take_turn(&ctx.cast()).await?) }
            })
            .on_answer(
                move |_: HandoffAgentUserRequest, answer: Vec<Message>, ctx: TalkContext| {
                    let (rules, host) = (Arc::clone(&rules), host.clone());
                    async move { Ok(rules.take_answer(answer, &host, &ctx).await?) }
                },
            )
            .build()
    }

    /// The person said something. Nothing means the end.
    async fn take_answer(
        &self,
        answer: Vec<Message>,
        host: &AgentHost,
        ctx: &TalkContext,
    ) -> Result<()> {
        if answer.is_empty() {
            return Ok(());
        }
        let answer = from_person(answer);
        if let Some(other) = &self.answers_go_to {
            self.hear_person(answer, ctx);
            ctx.send_to(&**other, YourTurn { handoffs: 0 });
            return Ok(());
        }
        host.add(answer);
        host.take_turn(&ctx.cast()).await
    }

    /// Keeps the messages of a person, and tells them to the others.
    fn hear_person(&self, messages: Vec<Message>, ctx: &TalkContext) {
        let shared = self.share(&messages, None);
        self.memory.with(|talk| {
            talk.handoffs = 0;
            talk.prompts = 0;
            talk.add(&shared);
            talk.waiting.extend(messages);
        });
        tell(shared, ctx);
    }

    /// Runs the agent until it gives the conversation away, a person must speak, or the conversation ends.
    async fn take_turn(&self, host: &AgentHost, ctx: &TalkContext) -> Result<()> {
        // These messages came from outside of the team: a person spoke, or answered a question about a tool.
        let new = host.take_waiting();
        let is_answer = !new.is_empty() && clean_conversation(new.iter().cloned()).is_empty();
        if is_answer {
            // They must follow their question directly. What the others said since then comes with the next turn.
            host.add(new);
        } else if !new.is_empty() {
            self.hear_person(new, ctx);
        }
        if self.is_over().await? {
            return Ok(());
        }
        if !is_answer {
            host.add(self.memory.with(|talk| std::mem::take(&mut talk.waiting)));
        }
        while let Some(answer) = self.run(host, ctx).await? {
            if self.gave_away(&answer, ctx) || self.is_over().await? {
                return Ok(());
            }
            if !self.goes_on_alone() {
                ctx.ask::<_, Vec<Message>>(HandoffAgentUserRequest {
                    agent_response: answer,
                });
                return Ok(());
            }
            if self.is_over().await? {
                return Ok(());
            }
            host.add(self.memory.with(|talk| std::mem::take(&mut talk.waiting)));
        }
        Ok(())
    }

    /// What the others get of these messages.
    fn share(&self, messages: &[Message], speaker: Option<&str>) -> Vec<Message> {
        share(messages, speaker, self.shared_calls, &self.handoff_tools)
    }

    async fn is_over(&self) -> Result<bool> {
        let conversation = self.memory.with(|talk| Arc::clone(&talk.conversation));
        self.termination.is_met(&conversation).await.map_err(known)
    }

    /// One run of the agent. There is no answer while it asks about a tool.
    async fn run(&self, host: &AgentHost, ctx: &TalkContext) -> Result<Option<AgentResponse>> {
        let mut unfinished = Unfinished(Some(&self.memory));
        let answer = host.run(&ctx.cast()).await?;
        unfinished.0 = None;
        // The session of the agent has them now.
        drop(host.take_waiting());
        if let Some(answer) = &answer {
            let shared = self.share(&answer.messages, Some(&self.id));
            self.memory.with(|talk| talk.add(&shared));
            tell(shared, ctx);
        }
        Ok(answer)
    }

    /// Gives the conversation to the agent that this one named. At the limit, a person must say how it goes on.
    fn gave_away(&self, answer: &AgentResponse, ctx: &TalkContext) -> bool {
        let next = self.memory.with(|talk| {
            let called = std::mem::take(&mut talk.called);
            let (target, result) = requested(&called, answer)?;
            // The model service wants a result for each call, so the agent gets it with its next turn.
            talk.waiting.push(result.clone());
            talk.prompts = 0;
            Some((target, talk.handoffs))
        });
        let Some((target, handoffs)) = next else {
            return false;
        };
        if self.max_handoffs.is_some_and(|limit| handoffs >= limit) {
            // Safe in a log: `handoffs` is a number.
            warn!(handoffs, "the agents give the conversation around");
            ctx.warn(format!(
                "The agents gave the conversation away {handoffs} times without a message of a person. The handoff from '{}' to \
                 '{target}' waits for one.",
                self.id
            ));
            self.memory.with(|talk| talk.prompts = usize::MAX);
            return false;
        }
        let handoffs = handoffs.saturating_add(1);
        ctx.send_to(target.as_str(), YourTurn { handoffs });
        let source = self.id.to_string();
        ctx.emit(HANDOFF_SENT, HandoffSentEvent { source, target });
        true
    }

    /// Writes a prompt in place of the person, when the agent can work without one.
    fn goes_on_alone(&self) -> bool {
        self.memory.with(|talk| {
            if talk.prompts >= self.max_prompts {
                talk.prompts = 0;
                return false;
            }
            talk.prompts += 1;
            let prompt = [Message::user(self.prompt.as_str())];
            talk.add(&prompt);
            talk.waiting.extend(prompt);
            true
        })
    }
}

/// Forgets the handoffs of a run that failed or was stopped. A later run can use the same call id again.
struct Unfinished<'a>(Option<&'a Memory<Talk>>);

impl Drop for Unfinished<'_> {
    fn drop(&mut self) {
        if let Some(memory) = self.0 {
            memory.with(|talk| talk.called.clear());
        }
    }
}

/// Gives the messages to all other agents.
fn tell(messages: Vec<Message>, ctx: &TalkContext) {
    if !messages.is_empty() {
        ctx.send(Heard { messages });
    }
}

/// An error of this library stays the same error.
fn known(error: BoxError) -> Error {
    match error.downcast::<Error>() {
        Ok(error) => *error,
        Err(error) => Error::other(error),
    }
}
