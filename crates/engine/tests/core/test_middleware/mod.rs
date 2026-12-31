//! Chains of middleware around a run, a model call and a tool call.

mod chains_of_each_kind;
mod contexts;
mod execution_control;
mod live_tools;
mod pipelines;
mod sets;
mod streaming;

use agent_framework_core::{Middleware, MiddlewareSet};

use super::chains::*;

/// Each place takes an object and a function as middleware, also side by side.
fn set_with<C: Place>(middleware: impl Middleware<C> + 'static) -> Chain<C> {
    vec![std::sync::Arc::new(middleware)]
}

/// How many middleware a set has for a run, a model call and a tool call.
fn sizes(set: &MiddlewareSet) -> [usize; 3] {
    [set.agent.len(), set.chat.len(), set.tool.len()]
}
