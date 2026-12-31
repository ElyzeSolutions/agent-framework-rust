//! The chat client of [Foundry Local](https://www.foundrylocal.ai), for models that run on this computer.
//!
//! The service of Foundry Local runs inside of your program. It has the Chat Completions API of `OpenAI` with some differences, and this
//! client knows them. With the feature `sdk` the client starts the service with the SDK of Microsoft:
//!
//! ```
//! # #[cfg(feature = "sdk")]
//! # async fn run() -> Result<(), agent_framework_core::types::Error> {
//! use agent_framework_core::types::Message;
//! use agent_framework_core::{ChatClient, ChatOptions, ChatRequest};
//! use agent_framework_foundry_local::FoundryLocalClient;
//!
//! // Downloads the model when it is not on this computer, and loads it.
//! let client = FoundryLocalClient::builder().model("phi-4-mini").build().await?;
//! let request = ChatRequest::new(vec![Message::user("Hello")], ChatOptions::default());
//! println!("{}", client.respond(request).finish().await?.text());
//! # Ok(())
//! # }
//! ```
//!
//! Without the feature, the program gives its own [`LocalService`]. The feature is off by default, because it needs a native library of
//! more than 100 MB at run time.
//!
//! # Options
//!
//! Besides the usual options, `extra` can have `top_k` (0 means no limit) and `extra_body`. `metadata` holds settings of the decoder as
//! texts, for example `random_seed`. What a model can do depends on the model.

mod builder;
mod client;
mod dialect;
#[cfg(feature = "sdk")]
mod sdk;
mod service;
mod setup;

pub use agent_framework_openai::client::ExtraHeaders;
pub use builder::FoundryLocalClientBuilder;
pub use client::FoundryLocalClient;
#[cfg(feature = "sdk")]
pub use foundry_local_sdk;
#[cfg(feature = "sdk")]
pub use sdk::SdkService;
pub use service::{Catalog, Device, Download, LocalModel, LocalService};

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
