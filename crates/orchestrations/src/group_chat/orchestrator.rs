//! The executor in the middle of a group chat.

use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Message, Result};
use agent_framework_workflows::{
    AgentExecutorResponse, BoxError, Executor, HandlerResult, Memory, WorkflowData,
};
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use super::manager::{GroupChatDecision, GroupChatManager, GroupChatState};
use crate::conversation::{Termination, shared, shared_answer, yield_message};
use crate::input::on_input;
use crate::leader::Leader;
use crate::team::{
    Envelope, GROUP_CHAT_EVENT, GroupChatEvent, GroupChatResponseMessage, Team, TeamContext,
};

const TERMINATED: &str = "The group chat has reached its termination condition.";
const MAX_ROUNDS: &str = "The group chat has reached the maximum number of rounds.";

type ChatContext = TeamContext<Envelope>;

/// The rules of one group chat.
pub(super) struct Orchestrator {
    pub(super) name: String,
    pub(super) team: Team,
    pub(super) manager: Leader<dyn GroupChatManager>,
    pub(super) max_rounds: Option<usize>,
    pub(super) termination: Termination,
    memory: Memory<Chat>,
}

/// What a checkpoint keeps.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Chat {
    #[serde(with = "shared")]
    conversation: Arc<Vec<Message>>,
    /// The rounds since the last input.
    round: usize,
    /// Who has the turn.
    speaker: Option<String>,
    /// Messages that the participants have not got yet.
    unsent: Vec<News>,
}

/// New messages, and who has them already.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct News {
    from: Option<String>,
    messages: Vec<Message>,
}

impl Orchestrator {
    pub(super) fn new(name: String, team: Team, manager: Leader<dyn GroupChatManager>) -> Self {
        Self {
            name,
            team,
            manager,
            max_rounds: None,
            termination: Termination::default(),
            memory: Memory::default(),
        }
    }

    pub(super) fn executor(self, id: Arc<str>) -> Result<Executor> {
        let build = Executor::builder(id)
            .kind("GroupChatOrchestrator")
            .holds_agents(self.manager.get().agents())
            .keep("chat", &self.memory);
        let one = Arc::new(self);
        let (saved, restored) = (Arc::clone(&one), Arc::clone(&one));
        let build = build
            .on_save(move || {
                let state = saved.manager.get().save();
                std::future::ready(
                    state
                        .map_err(BoxError::from)
                        .map(|state| [("manager".to_owned(), state)].into_iter().collect()),
                )
            })
            .on_restore(move |mut values| {
                let state = values.remove("manager").unwrap_or_default();
                std::future::ready(
                    restored
                        .manager
                        .get()
                        .restore(state)
                        .map_err(BoxError::from),
                )
            });
        let forgetful = Arc::clone(&one);
        let build = build.on_forget(move || {
            forgetful.memory.set(Chat::default());
            forgetful.manager.renew();
        });
        let started = Arc::clone(&one);
        let build = on_input(build, move |messages, ctx: ChatContext| {
            let one = Arc::clone(&started);
            async move { one.start(messages, &ctx).await }
        });
        let answered = Arc::clone(&one);
        build
            .on(on_answer(answered, |answer: AgentExecutorResponse| {
                answer.agent_response.messages
            }))
            .on(on_answer(one, |answer: GroupChatResponseMessage| {
                vec![answer.message]
            }))
            .build()
    }

    /// A person gave an input.
    async fn start(&self, messages: Vec<Message>, ctx: &ChatContext) -> HandlerResult {
        if messages.is_empty() {
            let text = "At least one Message is required to start the group chat workflow.";
            return Err(Error::new(ErrorKind::InvalidValue, text).into());
        }
        self.manager.get().start();
        self.memory.with(|chat| {
            chat.round = 0;
            chat.speaker = None;
            chat.add(None, messages);
        });
        if self.termination_is_met().await? {
            self.end(TERMINATED, ctx);
            return Ok(());
        }
        self.go_on(ctx).await
    }

    /// A participant answered.
    async fn take_answer(&self, messages: Vec<Message>, ctx: &ChatContext) -> HandlerResult {
        let speaker = ctx.source_id()?;
        let messages = shared_answer(messages, speaker);
        let (round, has_turn) = self.memory.with(|chat| {
            chat.add(Some(speaker.to_owned()), messages);
            let has_turn = chat.speaker.as_deref() == Some(speaker);
            if has_turn {
                chat.speaker = None;
            }
            (chat.round, has_turn)
        });
        let event = GroupChatEvent::ResponseReceived {
            round_index: round,
            participant_name: speaker.to_owned(),
        };
        ctx.emit(GROUP_CHAT_EVENT, event);
        if !has_turn {
            // Else a second answer would give the turn to two participants.
            // Safe in a log: `speaker` is the name of a participant.
            info!(
                speaker,
                "a participant spoke without the turn; the others hear it with the next message"
            );
            return Ok(());
        }
        if self.termination_is_met().await? {
            self.end(TERMINATED, ctx);
        } else if self.max_rounds.is_some_and(|limit| round >= limit) {
            warn!(round, "the group chat has reached max_rounds");
            self.end(MAX_ROUNDS, ctx);
        } else {
            self.go_on(ctx).await?;
        }
        Ok(())
    }

    async fn termination_is_met(&self) -> Result<bool, BoxError> {
        let conversation = self.memory.with(|chat| Arc::clone(&chat.conversation));
        self.termination.is_met(&conversation).await
    }

    /// Gives the turn to the next speaker, or ends the chat.
    async fn go_on(&self, ctx: &ChatContext) -> HandlerResult {
        let state = self.memory.with(|chat| GroupChatState {
            current_round: chat.round,
            participants: Arc::clone(&self.team.members),
            conversation: Arc::clone(&chat.conversation),
        });
        let manager = self.manager.get();
        let decision = manager.next(state, &ctx.cast()).await?;
        let (name, instruction) = match decision {
            GroupChatDecision::Speak { name, instruction } => (name, instruction),
            GroupChatDecision::End { message } => {
                self.end(message.as_deref().unwrap_or(TERMINATED), ctx);
                return Ok(());
            }
        };
        if !self.team.has(&name) {
            let text = format!(
                "Selection function returned unknown participant '{name}'. Valid participants: {}.",
                self.team.names()
            );
            return Err(Error::new(ErrorKind::Workflow, text).into());
        }
        self.broadcast(ctx);
        let round = self.memory.with(|chat| {
            chat.speaker = Some(name.clone());
            chat.round += 1;
            chat.round - 1
        });
        self.team.ask(&name, instruction, round, ctx);
        Ok(())
    }

    /// Gives each participant what it does not have yet.
    fn broadcast(&self, ctx: &ChatContext) {
        let unsent = self.memory.with(|chat| std::mem::take(&mut chat.unsent));
        let manager = self.manager.get();
        let news = unsent.into_iter().map(|one| News {
            messages: manager.share(one.messages),
            ..one
        });
        let news: Vec<News> = news.collect();
        for member in self.team.members.iter() {
            let from_others = |one: &&News| one.from.as_ref() != Some(&member.name);
            let messages = news.iter().filter(from_others);
            let messages: Vec<_> = messages.flat_map(|one| &one.messages).cloned().collect();
            if !messages.is_empty() {
                self.team.tell(&member.name, messages, ctx);
            }
        }
    }

    /// Yields the last message. The participants get it with the next input, together with the last answer.
    fn end(&self, text: &str, ctx: &ChatContext) {
        let message = Message::assistant(text).with_author(&*self.name);
        self.memory
            .with(|chat| chat.add(None, vec![message.clone()]));
        yield_message(ctx, message);
    }
}

impl Chat {
    fn add(&mut self, from: Option<String>, messages: Vec<Message>) {
        Arc::make_mut(&mut self.conversation).extend(messages.iter().cloned());
        self.unsent.push(News { from, messages });
    }
}

/// The handler for one kind of answer.
fn on_answer<M: WorkflowData>(
    one: Arc<Orchestrator>,
    read: fn(M) -> Vec<Message>,
) -> impl Fn(M, ChatContext) -> std::pin::Pin<Box<dyn Future<Output = HandlerResult> + Send>> + Send + Sync
{
    move |answer, ctx| {
        let one = Arc::clone(&one);
        Box::pin(async move { one.take_answer(read(answer), &ctx).await })
    }
}
