//! The clients of Amazon Bedrock for Agent Framework for Rust.
//!
//! - [`BedrockChatClient`] speaks the Converse API: text, images, reasoning, tools and structured answers, whole or as a stream.
//! - [`BedrockEmbeddingClient`] makes vectors with the Titan models.
//! - [`Builder`] makes both. It finds the region and the login.

pub mod client;
mod embedding;
pub mod request;
pub mod response;

pub use agent_framework_aws::{
    CredentialError, CredentialSource, Credentials, EnvironmentCredentials, Login,
};
pub use client::{AwsSession, BedrockChatClient, Builder};
pub use embedding::BedrockEmbeddingClient;

/// The name of the provider for traces.
pub(crate) const PROVIDER: &str = "aws.bedrock";
/// The namespace of this provider in the open properties of a content.
pub(crate) const NAMESPACE: &str = "bedrock";
/// The key for reasoning that only the service can read.
pub(crate) const REDACTED: &str = "redacted_reasoning";
/// The same key as older versions of the Python package wrote it. Saved conversations have it.
pub(crate) const OLD_REDACTED: &str = "bedrock.redacted_reasoning";

/// A JSON object of values that move into it. The macro `json!` would copy them, and a value can be a large image.
pub(crate) fn object<const N: usize>(fields: [(&str, serde_json::Value); N]) -> serde_json::Value {
    let fields = fields.into_iter();
    fields
        .map(|(key, value)| (key.to_owned(), value))
        .collect::<agent_framework_core::types::JsonMap>()
        .into()
}

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
