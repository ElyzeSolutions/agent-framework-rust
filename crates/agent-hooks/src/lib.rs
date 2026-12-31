//! The agent hooks contract ([AGENT-HOOKS-0.1](https://github.com/responsibleai/agent-hooks)) for Agent Framework for Rust.
//!
//! A hook of the contract, an [`Interceptor`](sdk::Interceptor), sees what an agent does at eight points, and can say no or change the
//! value before the agent uses it:
//!
//! | Point | When | A no |
//! | --- | --- | --- |
//! | `agent_startup` | a run starts | the run ends with an error |
//! | `input` | before the agent reads the messages of the caller | the run ends with an error |
//! | `pre_model_call` | before each request to the model | the run ends with an error |
//! | `post_model_call` | before the run uses the answer of the model | the run ends with an error |
//! | `pre_tool_call` | before a tool runs | the tool does not run, and the model reads why |
//! | `post_tool_call` | before the model gets a result | the result is gone, and the model reads why |
//! | `output` | before the caller gets the answer | the run ends with an error |
//! | `agent_shutdown` | the run is over | it is only written down |
//!
//! There are three ways to make the middleware. Each gives a [`MiddlewareSet`](agent_framework_core::MiddlewareSet) for one agent:
//!
//! - [`AgentHooks`]: hooks and settings in code, one session of the contract for each run.
//! - [`DeclaredHooks`]: the settings are in a document.
//! - [`HostSession`]: one session over several runs, with an emitter of the program.
//!
//! # What you can rely on
//!
//! - A hook that fails, panics or takes too long is a no, and it ends the run at each point, also at a tool.
//! - The caller of a stream gets nothing before `output` allowed the whole answer. So a run with hooks does not stream: all updates
//!   come at the end.
//! - Nothing is saved before the hooks allowed it. When a hook changes an answer, the history gets the changed one. With a history
//!   that is saved after each model call, `post_model_call` decides about the question and about each answer with calls for tools: they
//!   are saved before the tools start. The last text waits for `output` too. When `output` refuses it, or when the program ends before,
//!   the history has everything up to this text.
//! - A loop between the hooks and the agent works as without hooks: each round reads the rounds before it, also while their save waits.
//!   Nobody else reads them, and after a no they are gone.
//! - All events of a session come one after the other, also when several tools run at once. Each run has exactly one `agent_startup`
//!   and one `agent_shutdown`, also when its caller drops it.
//! - A change can add at most 1 MiB to a value, and a reason that the model reads has at most 1024 bytes.
//!
//! [`blocked`] finds the block in the error of a run.
//!
//! # What you must do
//!
//! - Put the set into the agent before all other middleware, and only one set into an agent. A middleware before the hooks can change
//!   what the hooks already allowed. A middleware after them is a part of the agent: the hooks see what it gives them.
//! - The hooks see messages, tools, arguments and results. They do not see the instructions, the other options, the additional
//!   properties of an answer, or the properties of a result that only the program reads.
//! - A tool that the service itself runs has no events of its own. Its call and its result are in `post_model_call`. A tool that the
//!   host of the program runs has no events either: its call is in `post_model_call`, and its result is in the next `input`.
//! - An agent that does not run its own model calls here, for example one on another machine, has only the events of the run. A hook for
//!   tools never sees the tools of such an agent. The other side also keeps its own conversation, with an answer that a hook refused.

mod agent;
mod block;
mod chat;
mod declaration;
mod guard;
mod limits;
mod run;
mod session;
mod settings;
mod tool;
mod wire;

/// The crate of the contract. It is a beta, so use it from here: then the versions always fit.
pub use agent_hooks as sdk;

pub use block::blocked;
pub use declaration::DeclaredHooks;
pub use session::HostSession;
pub use settings::AgentHooks;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
