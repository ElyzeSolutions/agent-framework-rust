//! Tests that Microsoft does not have.
#![cfg(test)]

#[path = "../common/events.rs"]
#[expect(dead_code, reason = "other tests use more of it")]
mod events;
#[path = "../common/fake_agent.rs"]
#[expect(dead_code, reason = "other tests use more of it")]
mod fake_agent;
#[path = "../common/http.rs"]
#[expect(dead_code, reason = "other tests use more of it")]
mod http;
#[path = "../common/logs.rs"]
mod logs;
#[path = "../common/remote.rs"]
#[expect(dead_code, reason = "other tests use more of it")]
mod remote;
#[path = "../common/site.rs"]
#[expect(dead_code, reason = "other tests use more of it")]
mod site;

mod both;
mod callers;
mod checks;
mod client;
mod executors;
mod hostile;
mod memory;
mod notes;
mod replaced;
mod sessions;
mod slow;
mod slow_limits;
mod stops;
mod tasks;
mod trust;
mod workflows;
