//! Tests that Microsoft does not have.
#![cfg(test)]

#[path = "../common/fake_agent.rs"]
#[expect(dead_code, reason = "other tests use more of it")]
mod fake_agent;
#[path = "../common/remote.rs"]
#[expect(dead_code, reason = "other tests use more of it")]
mod remote;
#[path = "../common/site.rs"]
#[expect(dead_code, reason = "other tests use more of it")]
mod site;

mod both;
mod callers;
mod sessions;
mod stops;
mod tasks;
