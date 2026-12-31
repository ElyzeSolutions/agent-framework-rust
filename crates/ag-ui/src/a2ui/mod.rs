//! Surfaces that a model designs (A2UI, "agent to user interface").
//!
//! The model of the agent calls one tool. A second model writes the components, and the client paints them while they arrive.
//!
//! - `settings`: what a program sets. `plan`: which runs of a server have surfaces.
//! - `agent`: puts the tool around an agent. `generate`: the tool.
//! - `design`: asks the second model until the surface is right. `prompt` writes its instructions, `check` and `references` find
//!   mistakes.
//! - `surface`: the operations for the client, and the last state of a surface in a conversation.
//! - `context` and `catalog`: the components of the client. `history`: the conversation for a model.

mod agent;
mod catalog;
mod check;
mod context;
mod design;
mod generate;
mod history;
mod plan;
mod prompt;
mod references;
mod settings;
mod surface;

pub use agent::A2uiAgent;
pub use check::{A2uiProblem, check_a2ui_components};
pub use context::{A2UI_SCHEMA_CONTEXT, A2uiContext};
pub(crate) use plan::{Plan, has_surfaces};
pub use prompt::A2uiGuidelines;
pub use settings::{A2ui, A2uiAttempt};
