//! The tests of the Python package `foundry_hosting_responses`.
#![cfg(test)]
#![expect(
    clippy::needless_pass_by_value,
    clippy::assert_is_empty,
    reason = "a test reads better with a JSON value in place, and with `is_empty`"
)]

#[path = "../../../mcp/tests/support/gate.rs"]
mod gate;
#[path = "../../../mcp/tests/support/http.rs"]
#[expect(dead_code, reason = "the tests of the crate `mcp` use more")]
mod mcp_http;
#[path = "../support/mod.rs"]
mod support;

mod test_native_responses;
mod test_request;
mod test_responses;
mod test_responses_int;
mod test_toolbox_hosting;
#[path = "../../../foundry/tests/common/toolboxes.rs"]
#[expect(dead_code, reason = "the tests of the crate `foundry` use more")]
mod toolboxes;
