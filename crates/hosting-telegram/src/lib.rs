//! Agents as a bot of Telegram.
//!
//! [`TelegramServer`] is the complete way: it takes the updates of the webhook, runs the agent and writes the answer into the chat.
//! [`TelegramBot`] calls the Bot API.
//!
//! For a server of your own there are the functions below. They need no network and work with the JSON of the Bot API:
//!
//! - [`telegram_chat_id`], [`telegram_session_id`], [`telegram_command`], [`telegram_callback_query_id`] and
//!   [`telegram_media_file`] read an update.
//! - [`telegram_to_run`] makes a run of an update.
//! - [`telegram_from_run`] and [`telegram_from_streaming_run`] make calls of the Bot API of an answer.
//!
//! ```
//! use agent_framework_hosting_telegram::{telegram_chat_id, telegram_command};
//! use serde_json::json;
//!
//! let update = json!({"update_id": 1, "message": {"chat": {"id": 5}, "text": "/echo@my_bot hello"}});
//! assert_eq!(telegram_chat_id(&update), Some(5));
//! assert_eq!(telegram_command(&update, Some("my_bot")).as_deref(), Some("/echo hello"));
//! ```

mod bot;
mod parsing;
mod rendering;
mod run;
mod server;
mod token;

pub use bot::{TelegramBot, TelegramRefusal};
pub use parsing::{
    TelegramFile, telegram_callback_query_id, telegram_chat_id, telegram_command,
    telegram_media_file, telegram_session_id,
};
pub use rendering::{
    StreamedMessage, TELEGRAM_MAX_CAPTION_LENGTH, TELEGRAM_MAX_TEXT_LENGTH, TelegramOperation,
    telegram_from_run, telegram_from_streaming_run,
};
pub use run::{ResolveFileUrl, telegram_to_run};
pub use server::{
    ChatRule, CommandReply, RecentUpdates, SECRET_HEADER, SeenUpdates, TelegramLimits,
    TelegramOrigin, TelegramServer, TelegramServerBuilder, TelegramTexts,
};

// Crates of others, for their types in this interface. The README names the versions.
#[cfg(feature = "axum")]
pub use axum;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
