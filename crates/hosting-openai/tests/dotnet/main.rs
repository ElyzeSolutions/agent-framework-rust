//! Behavior that only the .NET version tests.
#![cfg(test)]

mod content_type_event_generator_tests;
mod function_approval_tests;
mod id_generator_tests;
mod in_memory_responses_service_streaming_tests;
mod in_memory_responses_service_tests;
mod open_ai_http_api_integration_tests;
mod open_ai_responses_agent_resolution_integration_tests;
mod open_ai_responses_integration_tests;
mod open_ai_responses_isolation_tests;
mod response_citation_tests;
mod response_session_regression_tests;
mod server;
#[path = "../common/site.rs"]
mod site;
mod slow_store;
