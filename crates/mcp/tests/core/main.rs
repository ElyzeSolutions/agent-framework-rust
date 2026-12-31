//! Tests of Microsoft Agent Framework for Python. Each one keeps its name.
#![cfg(test)]
#![expect(
    clippy::needless_pass_by_value,
    clippy::assert_is_empty,
    reason = "a test reads better with a JSON value in place, and with `is_empty`"
)]

#[path = "../support/mod.rs"]
#[expect(dead_code, reason = "the other targets use these parts")]
mod support;

mod test_mcp;
mod test_mcp_http_auth;
mod test_mcp_observability;
mod test_mcp_skills;
