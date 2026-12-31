//! The tests of the Python package `foundry_hosting_responses` that need only a toolbox or its consents, and no host.
#![cfg(test)]
#![expect(
    clippy::needless_pass_by_value,
    reason = "helpers take the result of `json!`, and a reference at each call says nothing"
)]

#[path = "../../../mcp/tests/support/gate.rs"]
mod gate;
#[path = "../../../mcp/tests/support/http.rs"]
#[expect(dead_code, reason = "the tests of the crate mcp use more of it")]
mod mcp_http;
mod support;
mod test_responses;
mod test_toolbox_hosting;
#[path = "../common/toolboxes.rs"]
#[expect(dead_code, reason = "the tests of .NET use more of it")]
mod toolboxes;
