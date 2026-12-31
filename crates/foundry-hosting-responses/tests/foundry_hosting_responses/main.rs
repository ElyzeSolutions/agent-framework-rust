//! The tests of the Python package `foundry_hosting_responses`.
#![cfg(test)]
#![expect(
    clippy::needless_pass_by_value,
    clippy::assert_is_empty,
    reason = "a test reads better with a JSON value in place, and with `is_empty`"
)]

#[path = "../support/mod.rs"]
mod support;

mod test_native_responses;
mod test_request;
mod test_responses;
mod test_responses_int;
