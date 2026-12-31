//! Agents on top of the Claude Code program.
//!
//! [`ClaudeAgent`] is an [`Agent`](agent_framework_core::Agent) whose work happens in a Claude Code program on this computer. Each run
//! starts its own program and ends it. The session keeps the id of the conversation, and the next run goes on with it.
//!
//! ```no_run
//! use agent_framework_claude::ClaudeAgent;
//! use agent_framework_core::{AgentExt, Session, types::Result};
//!
//! # async fn example() -> Result<()> {
//! let agent = ClaudeAgent::builder()
//!     .instructions("You are a helpful assistant.")
//!     .built_in_tools(["Read", "Glob"])
//!     .build()?;
//! let session = Session::new();
//! let answer = agent.run("What is in this folder?").session(&session).await?;
//! println!("{}", answer.text());
//! # Ok(())
//! # }
//! ```
//!
//! **Tools.** Claude Code calls the tools of the framework in this process, over the connection that it has already.
//!
//! **Approvals.** With a session of the caller, a call that a person must allow ends the run with an approval request: a call of a tool
//! of the framework that needs an approval, and each question of Claude Code itself. The answer of the person goes into the next run.
//! Without a session such a call is refused, unless there is a callback that decides at once.
//!
//! **Trust.** Claude Code runs with the rights of this process. It gets only the variables of the environment that it needs, see
//! [`ClaudeOptions::inherit_environment`].

mod agent;
mod approvals;
mod builder;
mod callbacks;
mod client;
mod command;
mod messages;
mod options;
mod prompt;
mod run;
mod settings;
mod tools;
mod variables;
mod wire;

pub use agent::ClaudeAgent;
pub use agent_framework_program::{Launcher, Program, ProgramCommand, RunningProgram};
pub use builder::ClaudeAgentBuilder;
pub use callbacks::{
    ApprovalCallback, Hook, PermissionAnswer, PermissionCallback, PermissionQuestion,
};
pub use client::ClaudeClient;
pub use messages::{STRUCTURED_OUTPUT, structured_output};
pub use options::{ClaudeOptions, Skills, SystemPrompt, Thinking};
pub use settings::ClaudeSettings;
pub use tools::TOOLS_SERVER;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
