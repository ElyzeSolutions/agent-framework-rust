//! Graph workflows: executors that send typed messages along edges, in rounds that can be saved and continued.
//!
//! - [`Executor`]: a node. Async functions take messages, a [`Context`] sends messages and yields outputs.
//! - [`AgentExecutor`]: an agent as a node.
//! - [`WorkflowBuilder`]: connects executors. It checks the types at each edge before anything runs.
//! - [`Workflow`]: the checked graph.
//! - [`WorkflowAgent`]: a workflow that other parts use like an agent.
//! - [`WorkflowDrawing`]: a workflow as a drawing.
//! - [`FunctionWorkflow`]: the other way to write a workflow, as one async function with [`Step`]s.
//! - `evaluation`, with the feature `evaluation`: scores the agents and the output of a workflow.
//! - [`WorkflowData`]: what can travel. Plain JSON (`serde_json::Value`) can, too.

mod agent;
mod as_agent;
mod board;
mod checkpoint;
mod data;
mod drawing;
#[cfg(feature = "evaluation")]
pub mod evaluation;
mod event;
mod executor;
mod function;
mod graph;
mod message;
mod reserve;
mod run;
mod runner;
mod spans;
mod state;
mod workflow;

pub use agent::{
    AgentContext, AgentExecutor, AgentExecutorRequest, AgentExecutorResponse, AgentHost, AgentView,
    RunValues, agent_answer_messages, agent_question_id,
};
pub use as_agent::{
    RequestInfoArguments, RunCheckpoints, ShowSteps, WorkflowAgent, WorkflowAgentBuilder,
};
pub use checkpoint::{
    CheckpointStorage, FileCheckpointStorage, InMemoryCheckpointStorage, WorkflowCheckpoint,
    latest_checkpoint,
};
pub use data::{Any, At, Carries, DataType, DataTypes, DataValue, Open, WorkflowData};
pub use drawing::{DrawingFormat, WorkflowDrawing};
pub use event::{ErrorDetails, EventOrigin, RunState, WorkflowEvent};
pub use executor::{
    BoxError, Context, Delivery, Executor, ExecutorBuilder, HandlerResult, Memory, SubWorkflow,
    SubWorkflowRequest, SubWorkflowResponse,
};
pub use function::{FunctionOutput, FunctionWorkflow, FunctionWorkflowBuilder, RunContext, Step};
pub use graph::{
    Condition, Conversation, Designation, Edge, EdgeGroup, EdgeGroupKind, GraphProblem, Node,
    Selection, Switch, SwitchCase, WorkflowBuilder, WorkflowGraph, Yielded,
};
pub use message::{MessageKind, RequestInfo, WorkflowMessage, internal_source};
pub use run::{WorkflowResult, WorkflowRun, WorkflowStream};
pub use runner::{DeliveryStatus, EdgeRunner, Route, RunnerContext};
pub use spans::WorkflowSpan;
pub use state::State;
pub use workflow::Workflow;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
