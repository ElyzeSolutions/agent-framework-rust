//! The chat client and the embedding client of [Mistral AI](https://mistral.ai).
//!
//! ```no_run
//! use agent_framework_core::types::Message;
//! use agent_framework_core::{ChatClient, ChatOptions, ChatRequest};
//! use agent_framework_mistral::MistralChatClient;
//!
//! # async fn run() -> Result<(), agent_framework_core::types::Error> {
//! // The key comes from `MISTRAL_API_KEY`.
//! let client = MistralChatClient::builder().model("mistral-large-latest").build()?;
//! let request = ChatRequest::new(vec![Message::user("Hello")], ChatOptions::default());
//! let answer = client.respond(request).finish().await?;
//! println!("{}", answer.text());
//! # Ok(())
//! # }
//! ```

pub mod client;
mod connection;
pub mod embedding;
mod errors;
mod request;
mod response;

pub use agent_framework_transport::ServiceError;
pub use client::{MistralChatClient, MistralChatClientBuilder};
pub use embedding::{MistralEmbeddingClient, MistralEmbeddingClientBuilder};
pub use response::MistralAnswer;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
