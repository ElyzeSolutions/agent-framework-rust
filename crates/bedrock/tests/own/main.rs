//! Rules that the tests of Microsoft do not have.
#![cfg(test)]
#![expect(
    clippy::needless_pass_by_value,
    reason = "helpers take the result of `json!`, and a reference at each call says nothing"
)]

mod allowed_tools;
mod calls;
mod embedding;
mod errors;
mod format;
mod history;
mod login;
#[path = "../common/service.rs"]
#[expect(
    dead_code,
    reason = "some helpers are only for the tests of the Python package"
)]
mod service;
mod stream;
mod whole;
