//! The tests of .NET that no Python test covers.
#![cfg(test)]

mod copilot_studio_agent_tests;
#[path = "../common/service.rs"]
#[expect(dead_code, reason = "the other tests use more of it")]
mod service;
