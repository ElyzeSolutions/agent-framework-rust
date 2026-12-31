//! Takes updates from Telegram and lets the agent answer them.

mod answer;
mod builder;
mod origin;
mod seen;
#[cfg(feature = "axum")]
mod web;

use std::fmt;
use std::hint::black_box;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::Result;
use agent_framework_core::{Secret, StopToken};
use agent_framework_hosting::{AgentState, HostError, HostResult, Seats};
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use tokio::sync::{Semaphore, oneshot};
use tokio::time::timeout;

pub use builder::{CommandReply, TelegramLimits, TelegramServerBuilder, TelegramTexts};
pub use origin::{ChatRule, TelegramOrigin};
pub use seen::{RecentUpdates, SeenUpdates};

use crate::TelegramBot;
use answer::Reply;
use builder::CommandRule;

/// The header in which Telegram sends the secret of a webhook.
pub const SECRET_HEADER: &str = "x-telegram-bot-api-secret-token";

/// An agent behind the webhook of a bot. A clone is the same server.
///
/// - Only a request with the secret of the webhook counts, and only a chat that the program allows reaches the agent.
/// - An update that comes two times runs one time.
/// - A session belongs to one person in one chat. Two people in a group never share one. A topic of a forum has sessions of its own.
/// - A person never reads the text of an error.
///
/// Telegram gets its answer before the run. So a program calls [`close`](Self::close) before it ends.
///
/// ```no_run
/// use agent_framework_core::{Secret, types::Result};
/// use agent_framework_hosting::AgentState;
/// use agent_framework_hosting_telegram::{ChatRule, CommandReply, TelegramBot, TelegramServer};
///
/// # async fn start(state: AgentState, token: Secret, secret: Secret) -> Result<()> {
/// let server = TelegramServer::builder(state, TelegramBot::new(&token)?, secret, ChatRule::chats([5550001]))
///     .commands(|command, _| async move {
///         Ok(match command.as_str() {
///             "/new" => CommandReply::NewSession("A new conversation starts.".to_owned()),
///             _ => CommandReply::Ask,
///         })
///     })
///     .build()?;
/// server.register("https://example.com/telegram").await?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct TelegramServer(Arc<Site>);

struct Site {
    state: AgentState,
    bot: TelegramBot,
    secret: Secret,
    digest: [u8; 32],
    chats: ChatRule,
    limits: TelegramLimits,
    texts: TelegramTexts,
    parse_mode: Option<String>,
    commands: Option<Arc<CommandRule>>,
    seen: Arc<dyn SeenUpdates>,
    /// One for each run.
    places: Arc<Semaphore>,
    runs: u32,
    /// The messages of each person.
    people: Seats,
    stop: StopToken,
}

impl fmt::Debug for TelegramServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TelegramServer")
            .field("bot", &self.0.bot)
            .field("limits", &self.0.limits)
            .finish_non_exhaustive()
    }
}

impl TelegramServer {
    /// Tells Telegram to send the updates of the bot to this address, with the secret of this server.
    ///
    /// # Errors
    ///
    /// The address does not start with `https://`, or Telegram refused it.
    pub async fn register(&self, address: &str) -> Result<()> {
        self.0.bot.set_webhook(address, &self.0.secret).await
    }

    /// Checks the secret of a request. Do it before you read the body.
    ///
    /// The time that it takes does not say how much of a wrong secret was right.
    ///
    /// # Errors
    ///
    /// There is no secret, or it is a wrong one.
    pub fn check_secret(&self, given: Option<&[u8]>) -> HostResult<()> {
        let digest = Sha256::digest(given.unwrap_or_default());
        let pairs = digest.iter().zip(&self.0.digest);
        let difference = pairs.fold(0, |sum, (left, right)| black_box(sum | (left ^ right)));
        if black_box(difference) == 0 {
            Ok(())
        } else {
            Err(HostError::unauthorized())
        }
    }

    /// Takes one update, for a program with a router of its own. `secret` is the header [`SECRET_HEADER`].
    ///
    /// It returns before the run starts. An update that is not for the agent gives no error: Telegram would send it again.
    ///
    /// # Errors
    ///
    /// The secret is wrong, the body is no update, or the server has no place for a run now.
    pub async fn receive(&self, secret: Option<&[u8]>, body: &[u8]) -> HostResult<()> {
        self.check_secret(secret)?;
        let invalid = || HostError::invalid("The body is not an update of Telegram.");
        if body.len() > self.0.limits.body {
            return Err(HostError::too_large(self.0.limits.body));
        }
        let update: Value = serde_json::from_slice(body).map_err(|_| invalid())?;
        let id = update.get("update_id").and_then(Value::as_i64);
        let id = id.ok_or_else(invalid)?;
        let Some(origin) = TelegramOrigin::of(&update) else {
            tracing::debug!("an update of Telegram without a person was ignored");
            return Ok(());
        };
        if !self.0.chats.allows(&origin) {
            tracing::debug!("an update of a chat that is not allowed was ignored");
            return Ok(());
        }
        self.start(id, update, origin).await
    }

    async fn start(&self, id: i64, update: Value, origin: TelegramOrigin) -> HostResult<()> {
        let site = Arc::clone(&self.0);
        let places = Arc::clone(&site.places);
        let place = places.try_acquire_owned();
        let place = place.map_err(|_| HostError::busy("The bot has too much work now."))?;
        let key = site.key(&origin).map_err(|error| hidden(&error))?;
        let person = origin
            .person(site.bot.id())
            .map_err(|error| hidden(&error))?;
        let Some(waiting) = site.people.take(&person) else {
            tracing::warn!("a message was ignored, because its person has too many open ones");
            return Ok(());
        };
        let (told, hears) = oneshot::channel();
        // A task of its own: when Telegram ends the connection, a claimed update must still run.
        tokio::spawn(async move {
            let _held = (place, waiting);
            let claimed = site.seen.claim(site.bot.id(), id).await;
            let is_new = matches!(claimed, Ok(true));
            // Nobody hears it when Telegram ended the connection.
            let _ = told.send(claimed.map(drop).map_err(|error| hidden(&error)));
            if is_new {
                Reply::new(site, origin, key).answer(update).await;
            }
        });
        hears.await.unwrap_or_else(|_| Err(HostError::internal()))
    }

    /// Waits until all runs are finished, and takes no new update. Telegram sends new ones again, to the next instance of the program.
    ///
    /// Runs that work longer than `patience` are stopped in order, and their sessions are saved. When the future is dropped before,
    /// the server works again.
    pub async fn close(&self, patience: Duration) {
        let all = self.0.places.acquire_many(self.0.runs);
        let mut all = std::pin::pin!(all);
        let end = if let Ok(end) = timeout(patience, &mut all).await {
            end
        } else {
            self.0.stop.stop("the server closes");
            all.await
        };
        self.0.places.close();
        drop(end);
    }
}

/// The caller learns nothing about a failure of the server, and the log only its kind.
fn hidden(error: &agent_framework_core::types::Error) -> HostError {
    tracing::error!(kind = ?error.kind(), "an update of Telegram was not taken");
    HostError::internal()
}
