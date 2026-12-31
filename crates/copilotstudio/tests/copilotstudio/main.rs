//! The tests of the Python package `copilotstudio`.
#![cfg(test)]

#[path = "../common/listener.rs"]
mod listener;
#[path = "../common/service.rs"]
#[expect(dead_code, reason = "the other tests use more of it")]
mod service;
mod test_acquire_token;
mod test_copilot_agent;
