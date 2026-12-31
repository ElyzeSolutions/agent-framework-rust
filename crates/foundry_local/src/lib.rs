//! The chat client of [Foundry Local](https://www.foundrylocal.ai), for models that run on this computer.
//!
//! The service of Foundry Local runs inside of your program. It has the Chat Completions API of `OpenAI` with some differences, and this
//! client knows them. The program gives the service as a [`LocalService`], for example a small layer above the SDK of Microsoft:
//!
//! ```
//! # use std::sync::Arc;
//! # use agent_framework_foundry_local::LocalService;
//! # async fn run(service: Arc<dyn LocalService>) -> Result<(), agent_framework_core::types::Error> {
//! use agent_framework_core::types::Message;
//! use agent_framework_core::{ChatClient, ChatOptions, ChatRequest};
//! use agent_framework_foundry_local::FoundryLocalClient;
//!
//! // Downloads the model when it is not on this computer, and loads it.
//! let client = FoundryLocalClient::builder().model("phi-4-mini").service(service).build().await?;
//! let request = ChatRequest::new(vec![Message::user("Hello")], ChatOptions::default());
//! println!("{}", client.respond(request).finish().await?.text());
//! # Ok(())
//! # }
//! ```
//!
//! # Options
//!
//! Besides the usual options, `extra` can have `top_k` (0 means no limit) and `extra_body`. `metadata` holds settings of the decoder as
//! texts, for example `random_seed`. What a model can do depends on the model.

mod builder;
mod client;
mod dialect;
mod service;
mod setup;

pub use agent_framework_openai::client::ExtraHeaders;
pub use builder::FoundryLocalClientBuilder;
pub use client::FoundryLocalClient;
pub use service::{Catalog, Device, Download, LocalModel, LocalService};
