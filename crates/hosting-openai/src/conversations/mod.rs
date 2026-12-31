//! Conversations as the API of OpenAI has them.
//!
//! A [`ConversationStore`] keeps the items that people read again. The agent does not read them in each run: its session has the
//! messages. Only items that somebody added by hand go to the agent, with the next request in this conversation.

mod server;
mod store;
#[cfg(feature = "axum")]
mod web;

pub use server::ConversationsServer;
pub use store::{Conversation, ConversationStore, MemoryConversations};

pub(crate) use server::unknown;
