//! Tests of the .NET project `Microsoft.Agents.AI.Hosting.AGUI.AspNetCore.UnitTests` for behavior that no Python test covers.
#![cfg(test)]

#[path = "../ag_ui/support/mod.rs"]
#[expect(dead_code, unused_imports, reason = "the other tests use more of it")]
mod support;

mod agui_endpoint_route_builder_extensions_tests;
mod agui_request_scoped_agent_tests;
mod configure_agui_json_options_tests;
