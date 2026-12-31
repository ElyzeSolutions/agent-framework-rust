//! Tools, prompts and skills of MCP servers for Agent Framework.
//!
//! An [`McpServer`] is one server, over HTTP or as a child process. It gives its tools and prompts as tools of the framework, and
//! an agent takes it as a source of tools. An [`McpToolset`] is a context provider with the tools of several servers, and one server
//! that is down does not stop the others. With the feature `skills`, which is on by default, `McpSkillsSource` and `McpSkillCatalog`
//! give the skills of a server.
//!
//! ```no_run
//! # async fn example() -> agent_framework_core::types::Result<()> {
//! use agent_framework_core::Values;
//! use agent_framework_mcp::{ApprovalLists, McpServer};
//!
//! let docs = McpServer::http("docs", "https://mcp.example.com/mcp")
//!     .tool_name_prefix("docs")
//!     .approval(ApprovalLists::new().never(["search"]).default_needs_approval(true))
//!     .build()?;
//! let tools = docs.tools(&Values::new(), None).await?;
//! # Ok(())
//! # }
//! ```
//!
//! **Trust.** A server is a stranger. Its texts and hints go to the model or to the program, but they decide nothing: approval,
//! allowed names and limits come from the settings. Only arguments that a tool declares go to the server.
//!
//! **Questions.** A server can ask the person something. It gets a no, except when the program takes such questions with
//! [`McpServerBuilder::elicitation`].
//!
//! **Sign-in.** [`Credentials`] gives the headers of the person before each call. They never go into a session, a span or a log. A
//! sign-in that ended is [`McpError::SignInNeeded`] in the chain of causes of the error. With the feature `oauth`, the module `oauth` has the
//! complete sign-in of a person at the authorization server of an MCP server.
//!
//! **Logs.** The SDK below, the crate `rmcp`, writes each whole message at the level `trace`: arguments, results and errors. Keep that
//! level off for the target `rmcp` where the log must not have private data.

mod approval;
mod arguments;
mod challenge;
mod completion;
mod credentials;
mod elicitation;
mod error;
mod guard;
mod link;
mod names;
#[cfg(feature = "oauth")]
pub mod oauth;
mod on_demand;
mod progress;
mod questions;
mod remote;
mod result;
mod sampling;
mod schema_check;
mod sdk;
mod secrets;
mod server;
#[cfg(feature = "skills")]
mod skills;
mod tasks;
mod toolset;
mod trace;

pub use approval::{ApprovalLists, ApprovalRule};
pub use arguments::ExtraArguments;
pub use challenge::{Refusal, RefusalKind};
pub use completion::{Completion, CompletionRequest, CompletionTarget};
pub use credentials::{CallHeaders, Credentials};
pub use elicitation::{
    Elicitation, ElicitationAddress, ElicitationAnswer, ElicitationHandler, ElicitationRequest,
    ElicitationWants,
};
pub use error::{McpError, StartError};
pub use guard::{ServerAnswer, ServerGuard};
pub use link::{
    Answers, LinkFacts, LinkSetup, ListWatch, McpConnector, McpHost, McpLink, McpRequest,
    NamedRequest, Notice, SharedHeaders, Target,
};
pub use names::{normalize_name, prefixed_name};
pub use progress::CallProgress;
pub use remote::{RemoteKind, RemoteTool};
pub use result::{
    FailedResult, HOST_PAYLOAD, ResultContent, SECURITY_META, prompt_text, tool_contents,
};
pub use sampling::{Sampling, SamplingApproval, message_blocks};
pub use sdk::ServerCommand;
pub use server::{McpServer, McpServerBuilder, OnDemand};
#[cfg(feature = "skills")]
pub use skills::{
    CatalogCache, CatalogLimits, CatalogParts, McpSkill, McpSkillCatalog, McpSkillsSource,
};
pub use tasks::TaskOptions;
pub use toolset::{McpReport, McpToolset};

// Crates of others, for their types in this interface. The README names the versions.
pub use http;
#[cfg(feature = "http")]
pub use reqwest;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
