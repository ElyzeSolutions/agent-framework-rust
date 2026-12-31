//! Embeddings: a text or an image as a vector.
//!
//! The contract is in the core, so a provider of a model does not need this crate. Here are the layers around a client.

mod builder;
mod cache;
mod shared;
mod telemetry;

pub use agent_framework_core::embedding::{
    Embedding, EmbeddingClient, EmbeddingClientExt, EmbeddingClientInfo, EmbeddingOptions,
    Embeddings, IntoInputs,
};
pub use builder::{EmbeddingClientBuilder, EmbeddingLayers};
pub use cache::{EmbeddingCache, MemoryCache};
pub use shared::SharedCache;
pub use telemetry::TelemetryContent;
