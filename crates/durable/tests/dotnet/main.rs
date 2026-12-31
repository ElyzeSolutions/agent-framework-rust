//! The tests of .NET that no Python test covers.
#![cfg(test)]

#[path = "../bench/mod.rs"]
mod bench;

mod agent_entity_time_to_live_tests;
mod agent_run_handle_tests;
mod desk;
mod durable_agent_state_mailbox_tests;
mod durable_agent_state_retention_tests;
mod durable_ai_agent_proxy_tests;
mod durable_chat_history_provider_tests;
mod durable_streaming_workflow_run_tests;
mod durable_workflow_client_tests;
mod durable_workflow_runner_event_window_tests;
mod durable_workflow_runner_tests;
