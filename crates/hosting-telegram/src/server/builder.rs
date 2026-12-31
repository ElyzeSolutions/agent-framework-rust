//! The settings of a server.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{BoxFuture, Secret, StopToken};
use agent_framework_hosting::{AgentState, Seats};
use sha2::{Digest as _, Sha256};
use tokio::sync::Semaphore;

use super::{ChatRule, RecentUpdates, SeenUpdates, Site, TelegramOrigin, TelegramServer};
use crate::TelegramBot;

/// How much a server does at the same time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TelegramLimits {
    /// The most bytes of an update. The default is 1 MiB. A file is not a part of an update.
    pub body: usize,
    /// The most runs at the same time, with the ones that wait for a run in the same conversation. The default is 100. When all places
    /// are taken, Telegram gets an error and sends the update again later.
    pub runs: usize,
    /// The most messages of one person that run or wait, in all chats and topics of the bot. The default is 5. One more is ignored, so
    /// one person cannot take all places.
    pub waiting: usize,
    /// The longest time for one message, with its wait. The default is 10 minutes.
    pub run_time: Duration,
    /// The shortest time between two changes of a message. The default is one second. In a group it is three times as long, because
    /// Telegram allows a bot fewer messages there.
    pub interval: Duration,
}

impl Default for TelegramLimits {
    fn default() -> Self {
        Self {
            body: 1024 * 1024,
            runs: 100,
            waiting: 5,
            run_time: Duration::from_mins(10),
            interval: Duration::from_secs(1),
        }
    }
}

/// The texts that a server writes itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelegramTexts {
    /// The message until the first word of the answer.
    pub placeholder: String,
    /// What a person reads when a run failed. The reason is only in the log.
    pub failed: String,
}

impl Default for TelegramTexts {
    fn default() -> Self {
        Self {
            placeholder: "...".to_owned(),
            failed: "Sorry, something went wrong. Please try again.".to_owned(),
        }
    }
}

/// What a server does with a command.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum CommandReply {
    /// The agent answers it, as each other text.
    Ask,
    /// The person reads this text. The agent does not see the command.
    Say(String),
    /// The conversation starts from new, and the person reads this text. A history outside of the agent keeps its old messages, but this
    /// person does not come back to them.
    NewSession(String),
}

pub(super) type CommandRule =
    dyn Fn(String, TelegramOrigin) -> BoxFuture<'static, Result<CommandReply>> + Send + Sync;

/// Makes a [`TelegramServer`].
#[must_use = "a builder does nothing before `build`"]
pub struct TelegramServerBuilder {
    state: AgentState,
    bot: TelegramBot,
    secret: Secret,
    chats: ChatRule,
    limits: TelegramLimits,
    texts: TelegramTexts,
    parse_mode: Option<String>,
    commands: Option<Arc<CommandRule>>,
    seen: Arc<dyn SeenUpdates>,
}

impl fmt::Debug for TelegramServerBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TelegramServerBuilder")
            .field("bot", &self.bot)
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

impl TelegramServer {
    /// A server for this agent and this bot.
    ///
    /// The secret is a random text of your program. Telegram sends it with each update, so nobody else can write to the agent. The rule
    /// says which chats reach the agent.
    pub fn builder(
        state: AgentState,
        bot: TelegramBot,
        webhook_secret: Secret,
        chats: ChatRule,
    ) -> TelegramServerBuilder {
        TelegramServerBuilder {
            state,
            bot,
            secret: webhook_secret,
            chats,
            limits: TelegramLimits::default(),
            texts: TelegramTexts::default(),
            parse_mode: None,
            commands: None,
            seen: Arc::new(RecentUpdates::default()),
        }
    }
}

impl TelegramServerBuilder {
    /// Sets the limits.
    pub fn limits(mut self, limits: TelegramLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Sets the texts of the server.
    pub fn texts(mut self, texts: TelegramTexts) -> Self {
        self.texts = texts;
        self
    }

    /// Says how Telegram reads a complete answer, for example `HTML`. When the answer has a mistake in its marks, it stays plain.
    pub fn parse_mode(mut self, parse_mode: impl Into<String>) -> Self {
        self.parse_mode = Some(parse_mode.into());
        self
    }

    /// Answers commands such as `/new`. The function gets the command without the name of the bot. Commands for other bots never come
    /// here.
    pub fn commands<B>(
        mut self,
        rule: impl Fn(String, TelegramOrigin) -> B + Send + Sync + 'static,
    ) -> Self
    where
        B: Future<Output = Result<CommandReply>> + Send + 'static,
    {
        self.commands = Some(Arc::new(move |command, origin| {
            Box::pin(rule(command, origin))
        }));
        self
    }

    /// Remembers the updates here, for a program with more than one instance.
    pub fn seen(mut self, seen: Arc<dyn SeenUpdates>) -> Self {
        self.seen = seen;
        self
    }

    /// The server.
    ///
    /// # Errors
    ///
    /// The secret is empty, or it has a sign that Telegram does not send: only 1 to 256 letters, digits, `_` and `-` are possible. Or
    /// a limit is zero.
    pub fn build(self) -> Result<TelegramServer> {
        let secret = self.secret.expose();
        let is_part = |byte: u8| byte.is_ascii_alphanumeric() || b"_-".contains(&byte);
        if !(1..=256).contains(&secret.len()) || !secret.bytes().all(is_part) {
            let text = "The secret of a webhook needs 1 to 256 letters, digits, _ or -.";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        let limits = self.limits;
        let runs = u32::try_from(limits.runs).ok().filter(|runs| *runs > 0);
        let Some(runs) = runs.filter(|_| limits.waiting > 0 && limits.body > 0) else {
            let text = "The limits of a Telegram server must be larger than zero.";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        };
        Ok(TelegramServer(Arc::new(Site {
            digest: Sha256::digest(secret).into(),
            secret: self.secret,
            places: Arc::new(Semaphore::new(limits.runs.min(Semaphore::MAX_PERMITS))),
            runs,
            people: Seats::new(limits.waiting, usize::MAX),
            stop: StopToken::new(),
            state: self.state,
            bot: self.bot,
            chats: self.chats,
            limits,
            texts: self.texts,
            parse_mode: self.parse_mode,
            commands: self.commands,
            seen: self.seen,
        })))
    }
}
