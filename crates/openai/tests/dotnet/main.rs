//! The tests of .NET that no Python test covers.
#![cfg(test)]
#![expect(
    clippy::needless_pass_by_value,
    reason = "helpers take the result of `json!`, and a reference at each call says nothing"
)]

mod ai_json_schema_transform_cache_tests;
mod ai_json_utilities_tests;
#[path = "../common/answers.rs"]
#[expect(dead_code, reason = "the tests of Python use more of it")]
mod answers;
mod chat_client_agent_continuation_token_tests;
mod chat_client_structured_output_extensions_tests;
mod chat_response_format_tests;
mod client_headers_extensions_tests;
#[path = "../common/completions.rs"]
#[expect(dead_code, reason = "the tests of Python use more of it")]
mod completions;
#[path = "../common/decisions.rs"]
mod decisions;
#[path = "../common/embeddings.rs"]
#[expect(dead_code, reason = "the tests of Python use more of it")]
mod embeddings;
mod feature_usage_activation_tests;
mod foundry_hosted_request_tests;
mod hosted_mcp_server_tool_approval_mode_tests;
#[path = "../common/media.rs"]
#[expect(dead_code, reason = "the own tests use more of it")]
mod media;
mod open_ai_chat_client_tests;
mod open_ai_conversion_tests;
mod open_ai_decision_client_tests;
mod open_ai_embedding_generator_tests;
mod open_ai_hosted_file_client_tests;
mod open_ai_image_generator_tests;
mod open_ai_realtime_client_session_tests;
mod open_ai_realtime_client_tests;
mod open_ai_request_policies_tests;
mod open_ai_response_client_extensions_tests;
mod open_ai_response_client_tests;
mod open_ai_speech_to_text_client_tests;
mod open_ai_text_to_speech_client_tests;
#[path = "../common/requests.rs"]
#[expect(dead_code, reason = "the tests of Python use more of it")]
mod requests;
mod user_agent_policy_tests;
