//! Agents of Microsoft Copilot Studio.
//!
//! [`CopilotStudioAgent`] is an [`Agent`](agent_framework_core::Agent) whose work happens in Copilot Studio. A session keeps the id of
//! the conversation there. [`CopilotClient`] speaks the protocol, over each [`Transport`](agent_framework_transport::Transport).
//!
//! ```no_run
//! use agent_framework_copilotstudio::CopilotStudioAgent;
//! use agent_framework_core::{AgentExt, Session, types::Result};
//!
//! # async fn example() -> Result<()> {
//! let agent = CopilotStudioAgent::builder()
//!     .environment_id("00000000-0000-0000-0000-000000000000")
//!     .agent_identifier("contoso_guide")
//!     .token("the token of the person")
//!     .build()?;
//! let session = Session::new();
//! let answer = agent.run("What is the capital of France?").session(&session).await?;
//! println!("{}", answer.text());
//! # Ok(())
//! # }
//! ```

mod activity;
mod agent;
mod builder;
mod client;
mod connection;
mod events;
mod sign_in;

pub use activity::Activity;
pub use agent::CopilotStudioAgent;
pub use builder::CopilotStudioAgentBuilder;
pub use client::{Activities, CopilotClient, StreamLimits};
pub use connection::{AgentType, ConnectionSettings, PowerPlatformCloud};
pub use sign_in::{
    Account, DEFAULT_SCOPE, SignIn, SignInApp, SignInError, TokenRequest, acquire_token,
};

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
