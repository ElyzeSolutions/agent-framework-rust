//! Tests of rules that no test of Python and .NET covers.
#![cfg(test)]

mod decisions;
mod keys;
mod live;
#[path = "../common/media.rs"]
#[expect(dead_code, reason = "these tests use only a part of the clients")]
mod media;
mod offers;
mod run_ends;
#[path = "../core/test_observability/small_agent.rs"]
mod small_agent;
