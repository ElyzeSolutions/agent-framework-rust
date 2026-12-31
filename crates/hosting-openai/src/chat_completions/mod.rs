//! Agents behind the Chat Completions API of OpenAI.
//!
//! The functions here know no server: [`chat_completions_to_run`] turns the body of a request into a run, and
//! [`completion_from_run`] or [`CompletionChunks`] turn the run into an answer or into chunks.
//!
//! [`ChatCompletionsServer`] is the whole API on top of it, and gives a router with the feature `axum`. The API has no memory: the
//! caller sends the whole conversation with each request, and the server keeps nothing.
//!
//! The API has no form for an approval. An agent that asks for one belongs behind [`responses`](crate::responses).

mod answer;
mod chunks;
mod messages;
mod parts;
mod request;
mod server;
#[cfg(feature = "axum")]
mod web;

pub use answer::{CompletionHead, completion_from_run};
pub use chunks::{CompletionChunks, CompletionEvent};
pub use messages::messages_from_chat_completions;
pub use request::{ChatCompletionsRun, chat_completions_to_run};
pub use server::{ChatCompletionsReply, ChatCompletionsServer, CompletionReader};
