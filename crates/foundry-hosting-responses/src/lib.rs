//! Hosts agents and workflows with the Responses protocol of Microsoft Foundry.

mod answer;
mod clean;
mod common;
mod convert;
mod failure;
mod host;
mod ids;
mod output;
mod request;
mod server;
mod store;
#[cfg(feature = "testkit")]
#[doc(hidden)]
pub mod testkit;
mod workflow;

pub use host::{BackgroundSource, HistorySource, ResponsesHost};
pub use request::{InputFilter, RESPONSES_ALLOWED_REQUEST_FIELDS, ResponsesRequest};
pub use store::{
    FileResponses, ItemPage, MemoryResponses, ResponseOwner, ResponseStore, ServiceResponses,
};
pub use workflow::ResponsesWorkflowHost;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
