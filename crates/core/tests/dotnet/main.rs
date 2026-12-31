//! Tests of .NET for behavior that no Python test covers. Each one keeps its name.
#![cfg(test)]

mod ai_agent_chat_client_tests;
mod ai_function_factory_test;
mod ai_json_utilities_tests;
mod approval_required_ai_function_tests;
mod binary_embedding_tests;
mod chat_client_structured_output_extensions_tests;
mod chat_options_tests;
mod chat_response_format_tests;
mod decision_answer_tests;
mod decision_client_extensions_tests;
mod decision_client_metadata_tests;
mod decision_question_tests;
mod decision_request_tests;
mod decision_response_tests;
mod decision_unanswered_reason_tests;
mod decisions;
mod delegating_ai_function_tests;
mod delegating_decision_client_tests;
mod embedder;
mod embedding_generation_options_tests;
mod embedding_generator_extensions_tests;
mod embedding_tests;
mod feature_usage_tests;
mod function_call_content_tests;
mod generated_embeddings_tests;
mod support;
