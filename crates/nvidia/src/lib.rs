//! The embedding client of NVIDIA NIM for Agent Framework for Rust.
//!
//! [`NvidiaEmbeddingClient`] turns texts into vectors, with the service of NVIDIA or with a NIM container of your own.

mod answer;
mod batches;
mod builder;
mod client;
mod connection;
mod request;

pub use agent_framework_transport::ServiceError;
pub use builder::{Builder, NvidiaSettings};
pub use client::NvidiaEmbeddingClient;

/// The address of the service of NVIDIA.
pub const NVIDIA_URL: &str = "https://integrate.api.nvidia.com/v1";
/// The most texts in one request. The client splits a longer list.
pub const MOST_INPUTS: usize = 256;
/// The most bytes of the texts in one request. The service refuses a body above 2 MiB, so there is room for the other fields.
pub const MOST_BYTES: usize = 2_000_000;
