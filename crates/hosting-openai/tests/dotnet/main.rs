//! Behavior that only the .NET version tests.
#![cfg(test)]

mod agent_invocation_context_tests;
mod content_type_event_generator_tests;
mod endpoint_route_builder_extensions_tests;
mod function_approval_tests;
mod id_generator_tests;
mod in_memory_agent_conversation_index_tests;
mod in_memory_conversation_storage_tests;
mod in_memory_responses_service_streaming_tests;
mod in_memory_responses_service_tests;
mod memory_cache_extensions_tests;
mod open_ai_conversations_conformance_tests;
mod open_ai_conversations_isolation_tests;
mod open_ai_http_api_integration_tests;
mod open_ai_map_options_tests;
mod open_ai_response_request_info_builder_tests;
mod open_ai_responses_agent_compatibility_tests;
mod open_ai_responses_agent_resolution_integration_tests;
mod open_ai_responses_conformance_tests;
mod open_ai_responses_integration_tests;
mod open_ai_responses_isolation_tests;
mod open_ai_responses_serialization_tests;
mod open_ai_responses_tests;
mod open_ai_wire_value_tests;
mod response_citation_tests;
mod response_session_regression_tests;
mod server;
#[path = "../common/site.rs"]
mod site;
mod slow_store;
mod sort_order_extensions_tests;
mod streaming_event_conformance_tests;
