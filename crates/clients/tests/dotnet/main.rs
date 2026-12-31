//! Tests of Microsoft.Extensions.AI for the layers around a model client.
#![cfg(test)]

mod ai_json_utilities_tests;
mod configure_options_chat_client_tests;
mod configure_options_decision_client_tests;
mod decision_client_builder_tests;
mod decision_client_typed_extensions_tests;
mod decision_definition_tests;
mod decision_routing_proof_tests;
mod decision_typed_function_tests;
mod decisions;
mod delegating_chat_client_tests;
mod distributed_caching_chat_client_test;
mod failover_chat_client_tests;
mod function_invoking_realtime_client_tests;
mod image_generating_chat_client_tests;
#[path = "../common/live.rs"]
#[expect(dead_code, reason = "The own tests use the rest.")]
mod live;
mod ordered_failover_chat_client_tests;
mod routing_chat_client_tests;
mod routing_context_tests;
mod semantic_routing_chat_client_tests;
mod support;
mod use_delegate_chat_client_tests;
