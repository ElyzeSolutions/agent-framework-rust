//! The tests of .NET that no Python test covers.
#![cfg(test)]

mod agent_entity_expiry_chain_tests;
mod agent_entity_history_tests;
mod agent_entity_result_expiration_tests;
mod agent_entity_time_to_live_tests;
mod agent_run_handle_tests;
mod desk;
mod durable_agent_state_mailbox_tests;
mod durable_agent_state_retention_tests;
mod durable_agent_telemetry_tests;
mod durable_ai_agent_proxy_tests;
mod durable_chat_history_provider_tests;
mod entity;
