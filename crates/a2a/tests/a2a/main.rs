//! The tests of the Python package `a2a`.
#![cfg(test)]

#[path = "../common/events.rs"]
mod events;
#[path = "../common/fake_agent.rs"]
#[expect(dead_code, reason = "other tests use more of it")]
mod fake_agent;
#[path = "../common/http.rs"]
mod http;
#[path = "../common/kind.rs"]
mod kind;
#[path = "../common/remote.rs"]
#[expect(dead_code, reason = "other tests use more of it")]
mod remote;
mod test_a2a_agent;
mod test_a2a_executor;
mod test_a2a_group_chat;
mod test_utils;
