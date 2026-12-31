//! The tests of .NET that no Python test covers.
#![cfg(test)]
#![expect(
    clippy::needless_pass_by_value,
    clippy::assert_is_empty,
    reason = "a test reads better with a JSON value in place, and with `is_empty`"
)]

mod agent_framework_response_handler_telemetry_tests;
mod agent_framework_response_handler_tests;
mod agent_framework_response_handler_workflow_tests;
mod boxes;
mod foundry_agent_lifetime_tests;
mod foundry_listen_port_tests;
mod foundry_toolbox_request_lifetime_tests;
mod foundry_toolbox_response_contract_tests;
mod foundry_toolbox_response_scope_tests;
#[path = "../../../mcp/tests/support/gate.rs"]
mod gate;
mod hosted_user_id_tests;
mod input_converter_tests;
#[path = "../../../mcp/tests/support/http.rs"]
#[expect(dead_code, reason = "the tests of the crate mcp use more of it")]
mod mcp_http;
mod o_auth_consent_policy_handler_tests;
mod o_auth_consent_tool_invocation_tests;
mod output_converter_tests;
mod output_converter_workflow_tests;
#[path = "../support/mod.rs"]
#[expect(unused_imports, reason = "the other tests of this crate use the rest")]
mod support;
#[path = "../../../foundry/tests/common/toolboxes.rs"]
#[expect(dead_code, reason = "the tests of the crate foundry use more of it")]
mod toolboxes;
