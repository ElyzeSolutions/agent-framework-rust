//! The chat client and the embedding client of [Ollama](https://ollama.com), for a model on this machine, on another one or in the
//! cloud of Ollama.
//!
//! ```no_run
//! use agent_framework_core::types::Message;
//! use agent_framework_core::{ChatClient, ChatOptions, ChatRequest};
//! use agent_framework_ollama::OllamaChatClient;
//!
//! # async fn run() -> Result<(), agent_framework_core::types::Error> {
//! let client = OllamaChatClient::builder().model("qwen3").build()?;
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
pub use client::{OllamaChatClient, OllamaChatClientBuilder};
pub use embedding::{OllamaEmbeddingClient, OllamaEmbeddingClientBuilder};
pub use response::OllamaAnswer;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
