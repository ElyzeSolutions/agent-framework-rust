//! Clients for images, speech, files and vector stores for Agent Framework for Rust.
//!
//! Each kind of client is one trait, and each has its layers:
//!
//! - [`image`]: an [`ImageGenerator`](image::ImageGenerator) makes and changes images.
//! - [`speech`]: a [`SpeechToTextClient`](speech::SpeechToTextClient) writes down what somebody says, and a
//!   [`TextToSpeechClient`](speech::TextToSpeechClient) reads a text aloud.
//! - [`files`]: a [`FileClient`](files::FileClient) keeps files at the provider, for example for its code interpreter.
//! - [`realtime`]: a [`RealtimeClient`](realtime::RealtimeClient) opens live sessions with speech.
//! - [`stores`]: a [`VectorStoreClient`](stores::VectorStoreClient) makes files ready for the search tool of the provider.
//!
//! A request is one value with its options. Drop a future or a stream to stop the work.

mod data;
pub mod files;
pub mod image;
mod info;
mod layers;
mod media_types;
mod names;
mod private;
pub mod realtime;
pub mod speech;
pub mod stores;

pub use data::FileData;
pub use info::ServiceInfo;
pub use layers::Layers;
pub use media_types::{extension_of, media_type_of};

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
