//! Tests of Microsoft for .NET. Each one keeps its name in snake case.
#![cfg(test)]

mod anonymous_delegating_ai_agent_tests;
mod chat_client_agent_chat_history_management_tests;
mod chat_client_agent_partial_persistence_on_cancellation_tests;
mod function_invocation_delegating_agent_tests;
mod function_invoking_chat_client_approvals_tests;
mod function_invoking_chat_client_tests;
mod message_injecting_chat_client_tests;
mod per_service_call_chat_history_persisting_chat_client_tests;
