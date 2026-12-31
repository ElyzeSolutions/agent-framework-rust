//! The tests of behavior that only the .NET version covers.
#![cfg(test)]

mod agent_hooks_boundary_regression_tests;
mod agent_hooks_codec_tests;
mod agent_hooks_enforcement_tests;
mod agent_hooks_persistence_tests;
#[path = "../common/guards.rs"]
#[expect(dead_code, reason = "the tests of Python use more of it")]
mod guards;
#[path = "../common/runs.rs"]
#[expect(dead_code, reason = "the tests of Python use more of it")]
mod runs;
