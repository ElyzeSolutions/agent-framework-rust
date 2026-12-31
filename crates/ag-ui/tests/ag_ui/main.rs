//! The tests of the Python package `ag-ui`.
//!
//! Python reads attributes of objects. Here the helpers of `support` give everything as JSON, with the names that
//! Python uses, so a check reads the same in both languages.
#![cfg(test)]
#![expect(
    clippy::needless_pass_by_value,
    reason = "helpers take the result of `json!`, and a reference at each call says nothing"
)]

#[path = "../../../types/tests/core/logs.rs"]
mod logs;
mod support;
mod test_message_adapters;
mod test_tooling;
mod test_types;
mod test_utils;
