//! Own tests: behavior that only this library has, or that Microsoft does not test.
#![cfg(test)]

mod agent_host;
mod as_agent;
mod checkpoint_files;
mod checkpoints;
mod drawing;
mod evaluations;
mod function_agent;
mod functions;
mod halts;
mod host;
mod host_runs;
mod joins;
mod merges;
mod owner;
mod questions;
mod restores;
mod runs;
#[path = "../common/evaluations.rs"]
mod scored;
mod spans;
