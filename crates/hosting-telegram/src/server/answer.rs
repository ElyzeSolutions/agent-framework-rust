//! One update: the run of the agent in a task of its own, and here the messages to the chat.

use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_agent::SessionKey;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{Session, StopToken};
use agent_framework_hosting::{HostError, Outlet, Work, unless_stopped};
use futures_util::StreamExt as _;
use serde_json::Value;
use tokio::time::{Instant, sleep, timeout};

use super::builder::CommandReply;
use super::{Site, TelegramOrigin};
use crate::bot::pause_of;
use crate::parsing::{Command, message_of, telegram_media_file};
use crate::{
    StreamedMessage, TelegramOperation, telegram_callback_query_id, telegram_from_streaming_run,
    telegram_to_run,
};

/// How long a stopped run can take to end in order.
const GRACE: Duration = Duration::from_secs(10);

impl Site {
    pub(super) fn key(&self, origin: &TelegramOrigin) -> Result<SessionKey> {
        let owner = origin.owner(self.bot.id())?;
        self.state.key(&owner, &origin.session_id())
    }
}

/// What the task of the run says to the task of the chat.
enum Step {
    /// The message with this id shows the answer.
    Shown(i64),
    /// The next call.
    Call(TelegramOperation),
    /// The answer is complete.
    Answered,
    /// The run failed.
    Failed(ErrorKind),
}

pub(super) struct Reply {
    site: Arc<Site>,
    origin: TelegramOrigin,
    key: SessionKey,
}

impl Reply {
    pub(super) fn new(site: Arc<Site>, origin: TelegramOrigin, key: SessionKey) -> Self {
        Self { site, origin, key }
    }

    pub(super) async fn answer(self, update: Value) {
        if let Some(id) = telegram_callback_query_id(&update) {
            let fields = [("callback_query_id", id.into())];
            let seen = TelegramOperation::new("answerCallbackQuery", fields);
            log(self.site.bot.call_once(&seen).await, "answer a button");
        }
        match self.command(&update).await {
            Ok(CommandReply::Ask) => {}
            Ok(CommandReply::Say(text)) => return self.say(&text).await,
            Ok(CommandReply::NewSession(text)) => {
                let text = match self.forget().await {
                    Ok(()) => &text,
                    Err(error) => {
                        failed(error.kind());
                        &self.site.texts.failed
                    }
                };
                return self.say(text).await;
            }
            // Another bot of the group answers.
            Err(None) => return,
            Err(Some(error)) => {
                failed(error.kind());
                return self.say(&self.site.texts.failed).await;
            }
        }
        self.run(update).await;
    }

    /// An error without a cause means that the command is for another bot.
    async fn command(&self, update: &Value) -> Result<CommandReply, Option<Error>> {
        let Some(command) = Command::of(update) else {
            return Ok(CommandReply::Ask);
        };
        // Only a command with a name needs the name of this bot, so most messages need no call for it.
        if command.bot.is_some() && !command.is_for(self.site.bot.username().await?) {
            return Err(None);
        }
        let Some(rule) = &self.site.commands else {
            return Ok(CommandReply::Ask);
        };
        Ok(rule(command.normal(), self.origin.clone()).await?)
    }

    /// Puts an empty session in the place of the old one. A run that still works in it ends first, else it would save the old one again.
    ///
    /// The new one has an id of its own: a history outside of the agent finds its messages with the id, so the usual id of this person
    /// would bring the old conversation back.
    async fn forget(&self) -> Result<()> {
        let stop = StopToken::new();
        let wait = self.site.state.open(&self.key, &stop);
        let opened = tokio::select! {
            // Nobody can open a session that is too long, so no run works in it, and a new one is the way out.
            opened = wait => match opened {
                Err(error) if error.downcast_ref::<HostError>().is_none() => return Err(error),
                opened => opened.ok(),
            },
            why = self.halt() => return Err(Error::new(ErrorKind::Cancelled, why)),
        };
        self.site
            .state
            .set_session(&self.key, &Session::new())
            .await?;
        drop(opened);
        Ok(())
    }

    async fn say(&self, text: &str) {
        log(
            self.site.bot.call(&self.origin.say(text)).await,
            "say a text",
        );
    }

    /// Ends when the server closes, or when the time of this message is over.
    async fn halt(&self) -> &'static str {
        tokio::select! {
            _ = self.site.stop.stopped() => "the server closes",
            () = sleep(self.site.limits.run_time) => "the time of the message is over",
        }
    }

    async fn run(&self, update: Value) {
        let stop = StopToken::new();
        let run = Run {
            site: Arc::clone(&self.site),
            origin: self.origin.clone(),
            key: self.key.clone(),
            stop: stop.clone(),
        };
        let mut work = Work::start(stop.clone(), |out| async move {
            if let Err(error) = run.start(update, &out).await {
                out.send(Step::Failed(error.kind())).await;
            }
        });
        let mut chat = Chat::new(&self.site, &self.origin);
        let halted = tokio::select! {
            () = chat.follow(&mut work) => None,
            why = self.halt() => Some(why),
        };
        if let Some(why) = halted {
            stop.stop(why);
            if timeout(GRACE, chat.follow(&mut work)).await.is_err() {
                chat.fail(ErrorKind::TimedOut);
            }
        }
        chat.end().await;
    }
}

/// The side of the agent.
struct Run {
    site: Arc<Site>,
    origin: TelegramOrigin,
    key: SessionKey,
    stop: StopToken,
}

impl Run {
    async fn start(self, update: Value, out: &Outlet<Step>) -> Result<()> {
        let site = &self.site;
        let session = site.state.open(&self.key, &self.stop).await?;
        let request = match telegram_to_run(&update, Some(&site.bot)).await {
            // For example a sticker, or a note that somebody joined the group.
            Err(error) if error.kind() == ErrorKind::InvalidValue && !has_file(&update) => {
                return Ok(());
            }
            request => request?,
        };
        let agent = unless_stopped(&self.stop, site.state.agent()).await?;
        let first = self.origin.say(&site.texts.placeholder);
        let first = site.bot.call(&first).await?;
        let message_id = first.get("message_id").and_then(Value::as_i64);
        let message_id = message_id.ok_or_else(|| {
            let text = "Telegram gave no id for a new message.";
            Error::new(ErrorKind::IntegrationInvalidResponse, text)
        })?;
        out.send(Step::Shown(message_id)).await;
        let mut message = StreamedMessage::new(self.origin.chat_id, message_id);
        message.initial_text = Some(site.texts.placeholder.clone());
        message.parse_mode.clone_from(&site.parse_mode);
        let times = if self.origin.is_private() { 1 } else { 3 };
        message.interval = Some(site.limits.interval * times);
        let read = |stream| async move {
            let mut calls = pin!(telegram_from_streaming_run(stream, message));
            while let Some(call) = calls.next().await {
                out.send(Step::Call(call?)).await;
            }
            out.send(Step::Answered).await;
            Ok(())
        };
        session.run(&*agent, request, &self.stop, read).await
    }
}

fn has_file(update: &Value) -> bool {
    message_of(update).and_then(telegram_media_file).is_some()
}

/// The side of the person.
struct Chat<'a> {
    site: &'a Site,
    origin: &'a TelegramOrigin,
    shown: Option<i64>,
    /// The person reads a part of the answer.
    has_text: bool,
    /// A change that Telegram did not take yet. A newer one takes its place.
    open: Option<TelegramOperation>,
    /// Telegram wants no change before this time.
    quiet: Option<Instant>,
    is_answered: bool,
    is_failed: bool,
}

impl<'a> Chat<'a> {
    fn new(site: &'a Site, origin: &'a TelegramOrigin) -> Self {
        Self {
            site,
            origin,
            shown: None,
            has_text: false,
            open: None,
            quiet: None,
            is_answered: false,
            is_failed: false,
        }
    }

    /// Reads all steps. A second call goes on where a dropped one was.
    async fn follow(&mut self, work: &mut Work<Step>) {
        while let Some(step) = work.next().await {
            match step {
                Ok(Step::Shown(message_id)) => self.shown = Some(message_id),
                Ok(Step::Call(call)) if call.method == "editMessageText" => self.change(call).await,
                Ok(Step::Call(call)) => self.send(call).await,
                Ok(Step::Answered) => self.is_answered = true,
                Ok(Step::Failed(kind)) => self.fail(kind),
                Err(error) => self.fail(error.kind()),
            }
        }
    }

    /// The answer can be there already, when only its session was not saved. Then the person learns nothing.
    fn fail(&mut self, kind: ErrorKind) {
        failed(kind);
        self.is_failed |= !self.is_answered;
    }

    /// Changes the message. The answer goes on when it does not work: the next change has the whole text.
    async fn change(&mut self, call: TelegramOperation) {
        let call = self.open.insert(call);
        if self.quiet.is_some_and(|quiet| Instant::now() < quiet) {
            return;
        }
        match self.site.bot.call_once(call).await {
            Ok(_) => {
                self.open = None;
                self.has_text = true;
            }
            Err(error) => {
                self.quiet = pause_of(&error).map(|pause| Instant::now() + pause);
                tracing::debug!(kind = ?error.kind(), "a change of a message did not work");
            }
        }
    }

    async fn send(&mut self, call: TelegramOperation) {
        let is_photo = call.method == "sendPhoto";
        let call = if is_photo {
            self.origin.here(call)
        } else {
            call
        };
        let sent = self.site.bot.call(&call).await;
        match (is_photo, sent) {
            (false, Ok(_)) => self.shown = None,
            (true, Err(error)) => {
                failed(error.kind());
                self.is_failed = true;
            }
            (_, sent) => log(sent, "send a part of an answer"),
        }
    }

    /// Sends what is still open, and says when something failed.
    async fn end(mut self) {
        if let Some(mut call) = self.open.take() {
            let mut sent = self.site.bot.call(&call).await;
            let is_refused = |error: &Error| error.kind() == ErrorKind::IntegrationInvalidRequest;
            if sent.as_ref().is_err_and(is_refused) && call.payload.remove("parse_mode").is_some() {
                sent = self.site.bot.call(&call).await;
            }
            self.has_text |= sent.is_ok();
            if let Err(error) = sent {
                failed(error.kind());
                self.is_failed = true;
            }
        }
        if !self.is_failed {
            return;
        }
        let text = &self.site.texts.failed;
        // A part of an answer stays.
        let call = match self.shown.filter(|_| !self.has_text) {
            Some(message_id) => StreamedMessage::new(self.origin.chat_id, message_id).change(text),
            None => self.origin.say(text),
        };
        log(self.site.bot.call(&call).await, "say that a run failed");
    }
}

fn failed(kind: ErrorKind) {
    tracing::error!(?kind, "a message of Telegram got no complete answer");
}

fn log<T>(sent: Result<T>, what: &str) {
    if let Err(error) = sent {
        // Safe in a log: `what` is a text of this file.
        tracing::warn!(kind = ?error.kind(), "the bot could not {what}");
    }
}
