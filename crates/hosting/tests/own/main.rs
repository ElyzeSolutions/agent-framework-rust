//! Tests that Microsoft does not have.
#![cfg(test)]

mod errors;
mod journal;
mod options;
mod remembering;
mod seats;
mod sessions;
mod shelf;
mod web;
mod work;
mod workflow_state;
#[path = "../common/workflows.rs"]
#[expect(dead_code, reason = "other tests use more of it")]
mod workflows;
