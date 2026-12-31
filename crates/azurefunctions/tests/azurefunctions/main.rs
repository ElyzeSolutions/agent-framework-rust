//! The tests of the Python package `azurefunctions`.
#![cfg(test)]

mod host;
mod model;
mod reader;
mod replay;
#[path = "../stage/mod.rs"]
#[expect(dead_code, reason = "the own tests use the rest")]
mod stage;
mod test_app;
mod test_azurefunctions_workflow_initial_input;
mod test_entity_operation_privacy_af;
mod test_entity_schema_upgrade_af;
mod test_errors;
mod test_hitl_context;
mod test_migration_host_boundaries_af;
mod test_migration_json_af;
mod test_multi_agent;
mod test_native_json_payload_af;
mod test_poll_decode_privacy_af;
mod test_reader_storage_and_delivery_af;
mod test_retention_registration_af;
mod test_routes;
mod test_runtime_host_boundaries_af;
mod test_shared_state_consumers;
mod test_workflow;
mod test_workflow_agent_rejection_backlog;
mod test_workflow_child_provenance_af;
mod test_workflow_dispatch_admission_af;
mod test_workflow_generic_hitl_af;
mod test_workflow_hitl_lifecycle_af;
mod test_workflow_malformed_backlog_af;
mod test_workflow_protocol_boundaries_af;
