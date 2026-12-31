//! The clients of the `OpenAI` APIs for Agent Framework for Rust.
//!
//! - `client`: the client of the Responses API, and what all clients share: the settings, the credentials and the way to the service.
//! - `completions`: the client of the Chat Completions API. Many other services have this API too.
//! - `decisions`: the client of the Decisions API: closed questions with probabilities as answers.
//! - `embeddings`: the client of the Embeddings API.
//! - `media`: the clients for images, speech, files and vector stores.
//! - `request`: messages and options become the body of a request of the Responses API.
//! - `response`: the body of an answer, or its events, become an answer of the framework.

pub mod client;
pub mod completions;
pub mod decisions;
pub mod embeddings;
mod errors;
pub mod media;
pub mod request;
pub mod response;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
