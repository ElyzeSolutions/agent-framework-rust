//! The tests of .NET that no Python test covers.
#![cfg(test)]

#[path = "../bench/mod.rs"]
mod bench;
mod boundary;

mod agent_entity_expiry_chain_tests;
mod agent_entity_history_tests;
mod agent_entity_result_expiration_tests;
mod agent_entity_time_to_live_tests;
mod agent_run_handle_tests;
mod desk;
mod durable_activity_executor_tests;
mod durable_agent_failure_delivery_tests;
mod durable_agent_state_mailbox_tests;
mod durable_agent_state_retention_tests;
mod durable_agent_telemetry_tests;
mod durable_ai_agent_proxy_tests;
mod durable_chat_history_provider_tests;
mod durable_configuration_composition_tests;
mod durable_edge_map_switch_tests;
mod durable_executor_dispatcher_tests;
mod durable_streaming_workflow_run_tests;
mod durable_workflow_client_tests;
mod durable_workflow_context_tests;
mod durable_workflow_options_tests;
mod durable_workflow_runner_event_window_tests;
mod durable_workflow_runner_tests;
mod durable_workflow_runner_trust_boundary_tests;
mod entity;
mod sub_workflow_typed_routing_tests;
