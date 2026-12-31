//! The tests of Python for the package `agent-framework-devui`.
#![cfg(test)]

#[path = "../common/azure.rs"]
mod azure;
mod helpers;
#[path = "../common/site.rs"]
mod site;
mod test_approval_validation;
mod test_checkpoints;
mod test_cleanup_hooks;
mod test_conversations;
mod test_deployment;
mod test_discovery;
mod test_execution;
mod test_mapper;
mod test_multimodal_workflow;
mod test_openai_sdk_integration;
mod test_schema_generation;
mod test_server;
