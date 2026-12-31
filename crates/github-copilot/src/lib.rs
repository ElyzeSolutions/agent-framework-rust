//! Agents on top of the GitHub Copilot program.
//!
//! [`GitHubCopilotAgent`] is an [`Agent`](agent_framework_core::Agent) whose work happens in a GitHub Copilot program on this computer.
//! It speaks with the program through the official SDK, [`copilot_sdk`].
//!
//! ```no_run
//! use agent_framework_core::{AgentExt, Session, types::Result};
//! use agent_framework_github_copilot::{CopilotOptions, GitHubCopilotAgent};
//!
//! # async fn example() -> Result<()> {
//! let agent = GitHubCopilotAgent::builder()
//!     .instructions("You are a helpful assistant.")
//!     .options(CopilotOptions {
//!         model: Some("gpt-5".into()),
//!         ..CopilotOptions::default()
//!     })
//!     .build()?;
//! let session = Session::new();
//! let answer = agent.run("What is in this folder?").session(&session).await?;
//! println!("{}", answer.text());
//! # Ok(())
//! # }
//! ```
//!
//! **Tools.** Copilot calls the tools of the framework in this process, over the connection that it has already.
//!
//! **Approvals.** With a session of the caller, a question that a person must answer ends the run with an approval request: a call of a
//! tool of the framework that needs an approval, and each question of Copilot itself. The answer of the person goes into the next run.
//! Without a session such a call is refused. A function can answer at once: [`CopilotOptions::with_permissions`].
//!
//! **Trust.** Copilot runs with the rights of this process. It gets only the variables of the environment that it needs, see
//! [`ProgramOptions::inherit_environment`]. Hooks in the working folder do not run, see [`CopilotOptions::enable_file_hooks`].

mod agent;
mod answer;
mod approvals;
mod builder;
mod callbacks;
mod client;
mod desk;
mod events;
mod hooks;
mod locks;
mod open;
mod options;
mod permissions;
mod prompt;
mod run;
mod session;
mod settings;
mod telemetry;
mod tools;
mod watch;
mod work;

pub use agent::GitHubCopilotAgent;
pub use agent_framework_program::{Launcher, Program, ProgramCommand, RunningProgram};
pub use builder::GitHubCopilotAgentBuilder;
pub use callbacks::{ApprovalCallback, PermissionCallback, PermissionQuestion, PreToolUseCallback};
pub use client::ProgramOptions;
pub use copilot_sdk;
pub use options::{CopilotOptions, SessionSetup};
pub use settings::GitHubCopilotSettings;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
