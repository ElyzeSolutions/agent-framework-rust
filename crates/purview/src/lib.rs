//! Policies of Microsoft Purview for Agent Framework for Rust.
//!
//! A middleware sends what a person writes and what the model answers to Purview. When a policy of the company forbids a text, the
//! person gets a short message in its place.
//!
//! - [`PurviewPolicyMiddleware`] stands around a run: the input of the caller and the answer of the agent.
//! - [`PurviewChatPolicyMiddleware`] stands around each model call. It also sees what context providers add and what tools give.
//!
//! Both read a streamed answer to its end before the reader gets a part of it. When a check is not possible, the run fails, unless
//! [`PurviewSettings`] says something else.
//!
//! ```no_run
//! use agent_framework_purview::{PurviewClient, PurviewProcessor, PurviewSettings};
//! use agent_framework_transport::TokenCredential;
//!
//! # #[cfg(feature = "reqwest")]
//! # fn make(credential: impl TokenCredential + 'static) -> agent_framework_core::types::Result<()> {
//! let settings = PurviewSettings::new("My application");
//! let client = PurviewClient::new(credential, &settings)?;
//! let processor = PurviewProcessor::new(client, settings);
//! let around_the_run = processor.agent_middleware();
//! let around_each_call = processor.chat_middleware();
//! # Ok(())
//! # }
//! ```
//!
//! A check of a content asks the credential for a token of the tenant of the person. So the credential must know tenants. For one that
//! signs in to only one tenant, name it with [`OneTenant`](agent_framework_transport::OneTenant).

mod cache;
mod client;
mod error;
mod jobs;
mod middleware;
pub mod model;
mod processor;
mod settings;
mod token;

pub use cache::{MemoryCache, PurviewCache, scopes_key};
pub use client::PurviewClient;
pub use error::PurviewFailure;
pub use middleware::{PurviewChatPolicyMiddleware, PurviewPolicyMiddleware};
pub use processor::{PolicyCheck, PurviewProcessor, Verdict};
pub use settings::{PurviewAppLocation, PurviewLocationType, PurviewSettings};
pub use token::TokenInfo;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
