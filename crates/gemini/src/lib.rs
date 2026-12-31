//! The clients of Gemini for Agent Framework for Rust: the Gemini Developer API and Vertex AI.
//!
//! - `client`: the chat client.
//! - `embedding`: the embedding client, for texts, images, sound and video.
//! - `tools`: tools that Google runs, for example its search.
//! - `credentials`: signs in at Vertex AI with the credentials of Google Cloud on this machine.
//! - `connection`: where a client goes and how it signs in. Both clients share it.

pub mod client;
pub mod connection;
#[cfg(feature = "google-auth")]
pub mod credentials;
pub mod embedding;
mod errors;
mod request;
mod response;
mod signatures;
pub mod tools;

pub use agent_framework_core::Environment;
pub use agent_framework_transport::ServiceError;
pub use client::{GeminiChatClient, GeminiChatClientBuilder};
pub use embedding::{GeminiEmbeddingClient, GeminiEmbeddingClientBuilder};
pub use request::RequestBody;
pub use response::{GeminiAnswer, GeminiPart};

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
