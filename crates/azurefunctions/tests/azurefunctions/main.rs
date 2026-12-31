//! The tests of the Python package `azurefunctions`.
#![cfg(test)]

mod host;
mod model;
mod reader;
mod replay;
mod test_app;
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
