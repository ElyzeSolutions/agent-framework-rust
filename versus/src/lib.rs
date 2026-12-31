//! Compares two agent frameworks on the wire.
//!
//! A [`Scenario`] describes an agent, its tools, a scripted model and the turns of a conversation. A [`Runner`] plays it
//! against the [`ModelServer`], and the [`Outcome`] holds everything that a program outside the framework can see.
//! `README.md` explains the scenario format and the rules of the comparison.

mod answer;
mod check;
mod compare;
mod error;
mod layout;
mod model;
mod normalize;
mod outcome;
mod play;
mod runner;
mod scenario;
mod store;
mod wire;

pub use answer::{
    Answer, Arguments, Call, CitedText, Failure, HttpError, Item, Pieces, Raw, Reasoning, Usage,
};
pub use compare::{Difference, differences};
pub use error::Error;
pub use model::{Answers, EndlessServer, ModelServer, Script, Served};
pub use normalize::normalize;
pub use outcome::{Outcome, RequestRecord, RunError, TurnOutcome};
pub use play::{play, sent_events};
pub use runner::{Program, Runner};
pub use scenario::{
    Agent, Approval, Compaction, Context, Decision, History, HostResult, McpServer, McpTool,
    Middleware, Mode, Scenario, StandingApprovals, Stop, StoredHistoryCompaction, Telemetry, Tool,
    ToolResult, Turn, Workflow,
};
pub use store::{LoadedScenario, Store};

/// The result of a function in this crate.
pub type Result<T> = std::result::Result<T, Error>;
