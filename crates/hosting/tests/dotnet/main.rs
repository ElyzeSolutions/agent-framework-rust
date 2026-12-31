//! Behavior that only the .NET version tests.
#![cfg(test)]

mod agent_host_builder_extensions_tests;
mod agent_hosting_service_collection_extensions_tests;
mod host_application_builder_agent_extensions_tests;
mod host_application_builder_workflow_extensions_tests;
mod hosted_workflow_state_tests;
mod isolation_key_provider_tests;
mod isolation_key_scoped_agent_session_store_factory_tests;
#[path = "../common/workflows.rs"]
#[expect(dead_code, reason = "other tests use more of it")]
mod workflows;
