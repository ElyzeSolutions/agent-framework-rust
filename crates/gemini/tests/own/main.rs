//! Tests that the Python version does not have.
#![cfg(test)]
#![expect(
    clippy::needless_pass_by_value,
    reason = "helpers take the result of `json!`, and a reference at each call says nothing"
)]

mod allowed_tools;
mod continuation;
#[cfg(feature = "google-auth")]
mod credentials;
#[path = "../../../types/tests/core/logs.rs"]
mod logs;
mod requests;
#[path = "../common/service.rs"]
#[expect(
    dead_code,
    reason = "the tests of the Python package use the rest of it"
)]
mod service;
