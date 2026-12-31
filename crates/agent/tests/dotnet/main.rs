//! Tests of Microsoft for .NET. Each one keeps its name in snake case.
#![cfg(test)]

mod agent_run_options_tests;
mod agent_session_store_tests;
mod ai_context_provider_chat_client_tests;
mod ai_context_provider_tests;
mod chat_client_agent_partial_persistence_on_cancellation_tests;
mod chat_history_provider_tests;
mod chat_message_content_equality_tests;
mod chat_message_extensions_tests;
mod delegating_agent_session_store_tests;
mod delegating_ai_agent_tests;
mod feature_usage_activation_tests;
mod feature_usage_tests;
mod in_memory_chat_history_provider_tests;
mod message_ai_context_provider_agent_tests;
mod message_ai_context_provider_tests;
mod noted;
mod open_telemetry_agent_tests;
