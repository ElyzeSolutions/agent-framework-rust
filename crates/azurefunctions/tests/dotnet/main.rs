//! Tests for behavior that only the .NET version covers.
#![cfg(test)]

#[path = "../azurefunctions/host.rs"]
#[expect(dead_code, reason = "the tests of Python use the rest")]
mod host;
#[path = "../stage/mod.rs"]
#[expect(dead_code, reason = "the tests of Python use the rest")]
mod stage;

mod built_in_functions_workflow_json_endpoint_tests;
mod built_in_functions_workflow_routing_tests;
mod durable_agent_function_metadata_transformer_tests;
mod durable_task_client_workflow_extensions_tests;
mod function_metadata_factory_tests;
mod functions_durable_configuration_composition_tests;
