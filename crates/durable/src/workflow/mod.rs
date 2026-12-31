//! Durable workflows: a run goes on after a restart of the program.
//!
//! The scheduler keeps the history of a run. Each executor is a step, each agent is an entity with its own conversation, and a
//! workflow inside of another one is a run of its own. A worker that starts again reads the history and goes on with the first step
//! that has no result. A step that was running starts again, so an executor must bear to run twice for one message.
//!
//! ```no_run
//! use agent_framework_core::types::Result;
//! use agent_framework_durable::{DurableWorkflow, MemoryHub, Tasks, Worker, WorkflowClient};
//! use agent_framework_workflows::{Context, Executor, WorkflowBuilder};
//!
//! fn greeting() -> Result<agent_framework_workflows::Workflow> {
//!     let greet = Executor::function("greet", |name: String, ctx: Context<(), String>| async move {
//!         ctx.output(format!("Hello {name}"));
//!         Ok(())
//!     })?;
//!     WorkflowBuilder::new(&greet).name("greeting").build()
//! }
//!
//! # async fn example() -> Result<()> {
//! let mut tasks = Tasks::new();
//! DurableWorkflow::new(greeting)?.register(&mut tasks)?;
//! let hub = MemoryHub::new();
//! let worker = Worker::default().start_in_memory(&hub, tasks.into())?;
//! let client = WorkflowClient::new(hub, "greeting")?;
//! let outputs = client.run("Ada").await?;
//! assert_eq!(outputs[0].get::<String>().as_deref(), Some("Hello Ada"));
//! worker.stop().await
//! # }
//! ```

mod agents;
mod client;
mod flow;
mod ledger;
mod part;
mod progress;
mod questions;
mod register;
mod replay;
mod room;
mod step;
mod watch;
mod wire;

pub use client::WorkflowClient;
pub use progress::{RoundEvent, WorkflowPhase};
pub use register::DurableWorkflow;
pub use room::{CutData, StatusLimit};
pub use watch::{RunNews, WorkflowHandle};
pub use wire::WorkflowPlace;
