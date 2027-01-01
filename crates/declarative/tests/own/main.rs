//! Tests that do not come from Microsoft.
#![cfg(test)]

mod agent_calls;
mod agents;
mod formula;
mod functions;
mod holders;
mod hostile;
mod http;
mod powerfx;
mod questions;
mod restarts;
mod samples;
mod states;
#[expect(
    dead_code,
    unused_imports,
    unused_macros,
    reason = "these tests use only a part of it"
)]
#[path = "../support/mod.rs"]
mod support;
mod texts;
