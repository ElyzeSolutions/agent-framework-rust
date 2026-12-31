//! The conversations of the screen: the Conversations API of OpenAI, in memory.
//!
//! A conversation has one session. A run writes its messages there, and so does a caller that adds items. So a list always has both.

mod checkpoints;
mod items;
mod store;

pub use checkpoints::ConversationCheckpoints;
pub use store::{Conversation, Conversations, ItemPage, Order};
