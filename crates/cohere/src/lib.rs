//! The embedding client of Cohere for Agent Framework for Rust.
//!
//! [`CohereEmbeddingClient`] turns texts and images into vectors. A model like `embed-v4.0` puts both into one space, and it can also
//! make one vector of a text together with an image. The client goes to Cohere, or to a model of Cohere in Microsoft Foundry.

mod answer;
mod builder;
mod client;
mod connection;
mod input;

pub use agent_framework_transport::{
    CredentialError, ServiceError, TokenCredential, blocking_token, token_from,
};
pub use builder::{Builder, Cohere, Foundry};
pub use client::CohereEmbeddingClient;
pub use connection::FOUNDRY_SCOPE;

/// The address of Cohere.
pub const COHERE_URL: &str = "https://api.cohere.com";
/// The most inputs in one request. The client splits a longer list.
pub const MOST_INPUTS: usize = 96;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
