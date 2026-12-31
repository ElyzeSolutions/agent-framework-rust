//! Reads files with Azure Content Understanding for Agent Framework for Rust.
//!
//! [`ContentUnderstandingProvider`] takes documents, images, sound and videos out of the input of a run, lets the service read them, and
//! gives the model their text and their fields. [`ContentUnderstandingClient`] talks to the service.
//!
//! ```no_run
//! # use agent_framework_contentunderstanding::{ContentUnderstandingClient, ContentUnderstandingProvider};
//! # use agent_framework_transport::TokenCredential;
//! # fn show(credential: impl TokenCredential + 'static) -> agent_framework_core::types::Result<()> {
//! let client = ContentUnderstandingClient::with_token("https://my.services.ai.azure.com", credential)?;
//! let files = ContentUnderstandingProvider::new(client);
//! # Ok(())
//! # }
//! ```
//!
//! The files of people go to the service, and what the service reads in them goes to the model as a message of a person. A file can
//! hold text that tries to give orders to the model. So give the model only tools that the person may use.
//!
//! The text of a file is in the run that brought it. For later runs of the session, let the history save the messages of this provider
//! ([`SaveContext::Of`](agent_framework_core::SaveContext::Of) with its id), or put the files into a store for search with
//! [`FileSearch`].

mod client;
mod document;
mod files;
mod provider;
#[cfg(feature = "reqwest")]
mod ready;
mod render;
mod result;

pub use client::{API_VERSION, ContentUnderstandingClient, Operation, ServiceFailure, Source};
pub use document::{DocumentEntry, DocumentStatus};
pub use files::{MediaTypes, document_key};
pub use provider::{ContentUnderstandingProvider, DEFAULT_ID, DEFAULT_MAX_WAIT};
pub use render::{OutputSections, to_llm_input};
pub use result::{AnalysisResult, AnalysisWarning, AnalyzedContent, Page, Plain, Segment, Span};
pub use search::{FileSearch, FileSearchBackend, OpenAiFiles};

mod search;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
