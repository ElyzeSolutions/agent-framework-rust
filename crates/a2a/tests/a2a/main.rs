//! The tests of the Python package `a2a`.
#![cfg(test)]

#[path = "../common/http.rs"]
mod http;
#[path = "../common/remote.rs"]
#[expect(dead_code, reason = "other tests use more of it")]
mod remote;
mod test_a2a_agent;
mod test_utils;
