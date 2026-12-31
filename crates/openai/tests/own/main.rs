//! Tests that the Python version does not have.
#![cfg(test)]

mod calls;
mod credentials;
mod input;
mod prompt_cache;
mod python_requests;
#[path = "../common/requests.rs"]
#[expect(dead_code, reason = "the tests of Python use more of it")]
mod requests;
mod tools;
mod typed_answers;
