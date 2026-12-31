//! Agents behind the APIs of OpenAI.
//!
//! - [`responses`]: turns a request into a run and the run into an answer or into events. A server that stores answers is on top of it.
//! - [`conversations`]: conversations that people can read again, change and delete.
//! - [`chat_completions`]: the older API, without a store. The caller sends the whole conversation each time.
//!
//! The core of each part needs no web framework. With the feature `axum` each part also gives a router.

mod annotations;
pub mod chat_completions;
mod contents;
pub mod conversations;
mod input;
mod items;
mod media;
mod options;
mod page;
pub mod responses;
#[cfg(feature = "axum")]
mod web;

pub use options::{AllowedOptions, GENERATION_OPTIONS};
pub use page::{Page, Part};

// Crates of others, for their types in this interface. The README names the versions.
#[cfg(feature = "axum")]
pub use axum;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
