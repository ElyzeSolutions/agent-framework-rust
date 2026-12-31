//! Behavior of the Responses hosts that the tests of Python and .NET do not name for them.
#![cfg(test)]

#[path = "../../../mcp/tests/support/gate.rs"]
#[expect(dead_code, reason = "a toolbox can wait, and no test here needs it")]
mod gate;
#[path = "../../../mcp/tests/support/http.rs"]
#[expect(
    dead_code,
    clippy::needless_pass_by_value,
    reason = "the tests of the crate `mcp` use more"
)]
mod mcp_http;
#[path = "../support/mod.rs"]
#[expect(
    unused_imports,
    clippy::needless_pass_by_value,
    reason = "the other tests of this crate use the rest"
)]
mod support;
#[path = "../../../foundry/tests/common/toolboxes.rs"]
#[expect(
    dead_code,
    clippy::needless_pass_by_value,
    reason = "the tests of the crate `foundry` use more"
)]
mod toolboxes;

mod every_host;
mod forced;
mod parallel_calls;
mod toolbox;
mod turns;
mod whole;
