//! Lets an agent give work to other agents and go on while they work.
//!
//! [`BackgroundAgentsProvider`] gives the model tools that start a task, wait for it, read its result and continue it. Each task is a run
//! of its own, with its own session.
//!
//! **What a task gets.** The text that the model wrote, and nothing else: no messages, no approvals, no limits, no counters and no
//! handles of the outer run. See [`BackgroundAgentsProvider::shares_values`] for the values of the program.
//!
//! **How long a task lives.** Longer than the run that started it: the end, a stop or an error of that run, or a reader that goes away,
//! does not stop it. The next run of the session sees it. It ends with its answer, with [`BackgroundAgentsProvider::release_session`], or
//! when nobody has the provider or its [`BackgroundTasks`] any more, because then nobody could read the answer. No task lives longer than
//! the process. A session that another process loads shows such a task as [`BackgroundTaskStatus::Lost`].
//!
//! **Memory.** A result stays until the model clears the task or the program releases the session. So a program with many sessions calls
//! [`BackgroundAgentsProvider::release_session`] when it puts one away.

mod execution;
mod provider;
mod release;
mod runtime;
mod state;
mod texts;
mod tools;

pub use provider::BackgroundAgentsProvider;
pub use runtime::BackgroundTasks;
pub use state::{BackgroundTaskInfo, BackgroundTaskStatus};
