//! The contracts between the parts of Agent Framework for Rust.
//!
//! - [`ResponseStream`]: updates and one final answer.
//! - [`ChatClient`]: talks to a model.
//! - [`Tool`]: what a model can call.
//! - [`Session`]: the state of one conversation.
//! - [`Middleware`]: code around a run, a model call or a tool call.
//! - [`ContextProvider`]: adds messages, instructions and tools to a run, and learns from its answer.
//! - [`Agent`]: something that can run.
//! - [`decision`]: closed questions with probabilities as answers.
//! - [`embedding`]: texts and images as vectors.
//! - [`Settings`]: what a client reads from a file and from the environment.
//! - [`telemetry`]: what the parts tell about their work.
//!
//! A new field in a struct with a default is not a breaking change. So write `..Default::default()` at the end, also when you set all
//! fields.
//!
//! ```
//! use agent_framework_core::ChatOptions;
//!
//! let options = ChatOptions {
//!     temperature: Some(0.2),
//!     ..Default::default()
//! };
//! # assert!(options.model.is_none());
//! ```
//!
//! Each border is a small trait. So a part can change without the others, and a test can replace each part.

mod agent;
mod cache;
mod client;
mod clock;
mod compaction;
mod confirm;
pub mod decision;
pub mod embedding;
mod middleware;
mod observer;
mod options;
mod progress;
mod provider;
mod run;
mod session;
mod settings;
mod shared;
mod stop;
mod stream;
pub mod telemetry;
mod tool;
mod values;

pub use agent_framework_transcript as transcript;
pub use agent_framework_types as types;

pub use agent::{
    Agent, AgentExt, AgentInfo, AgentSetup, AgentStream, Compaction, HistorySetup, HostNote,
    IntoMessages, OwnState, OwnerMark, Run, RunRequest, StateId,
};
#[cfg(feature = "schema")]
pub use agent::{TypedAnswer, TypedRun};
pub use cache::CacheStore;
pub use client::{ChatClient, ChatRequest, ChatStream, ClientInfo, Delivery};
pub use clock::{Clock, SystemClock};
pub use compaction::{CompactionContext, CompactionStrategy, PreparedCompaction};
pub use confirm::{confirm_answer, confirm_end, is_local_call};
pub use middleware::{
    AgentContext, AsyncMiddleware, ChatContext, DetachedNext, Endpoint, GateAnswer, Halt,
    HiddenArguments, Middleware, MiddlewareFuture, MiddlewareSet, Next, Stage, ToolCall, ToolGate,
    from_async_fn, from_fn,
};
pub use observer::{PrefixPart, RunEvent, RunObserver, ToolStatus, Verdict};
pub use options::{
    AllowedTools, ChatOptions, Instructions, JsonSchemaFormat, ResponseFormat, ToolChoice, ToolMode,
};
pub use progress::{Progress, ProgressReader};
pub use provider::{
    Checkpoint, ContextProvider, FinishedTurn, History, HistoryBudget, HistoryStore, LoadedHistory,
    MessageFilter, SaveContext, SkipHistories, StoredMessages, Turn, stored_json,
};
pub use run::{
    CallPurpose, FinalReason, MessageSource, ModelCallInfo, PartialRun, RunControl, RunLimits,
};
pub use session::{InnerLease, RunLease, Session, StateValue, finite_json, keys};
pub use settings::{Environment, Secret, SettingValue, Settings, exactly_one};
pub use shared::share;
pub use stop::{StopReason, StopToken};
pub use stream::{Emitter, ResponseStream, StreamWatch};
#[cfg(feature = "schema")]
pub use tool::schema_of;
pub use tool::{
    ApprovalQuestion, ArgumentError, DescriptionFormat, Execution, ExposedTools, IntoToolOutput,
    IntoTools, Json, LiveTools, ParameterFormat, RecordTools, ResultProperties, Tool, ToolBody,
    ToolContext, ToolError, ToolRunner, ToolSpec, canonical_schema, describe_parameters,
    join_tools, same_arguments,
};
pub use tool::{ToolEffect, ToolGroup, ToolSource, ToolVisibility};
pub use values::Values;

use std::future::Future;
use std::pin::Pin;

/// A future that a trait object can return.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

// Crates of others, for their types in this interface. The README names the versions.
#[cfg(feature = "schema")]
pub use schemars;
pub use serde_json;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
