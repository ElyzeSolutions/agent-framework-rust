//! The embedding client of NVIDIA NIM for Agent Framework for Rust.
//!
//! It is the client of `OpenAI` with the settings, the limits and the options of NVIDIA. [`NvidiaEmbeddingClient`] turns texts into vectors, with the service of NVIDIA or with a NIM container of your own.

mod batches;
mod builder;
mod client;
mod dialect;

pub use agent_framework_openai::response::ServiceError;
pub use builder::{Builder, NvidiaSettings};
pub use client::NvidiaEmbeddingClient;

/// The address of the service of NVIDIA.
pub const NVIDIA_URL: &str = "https://integrate.api.nvidia.com/v1";
/// The most texts in one request. The client splits a longer list.
pub const MOST_INPUTS: usize = 256;
/// The most bytes of the texts in one request. The service refuses a body above 2 MiB, so there is room for the other fields.
pub const MOST_BYTES: usize = 2_000_000;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
