//! Tests of .NET for behavior that no Python test covers. Each one keeps its name. The JSON is the one of Python.
#![cfg(test)]

mod agent_response_tests;
mod agent_response_update_extensions_tests;
mod agent_response_update_tests;
mod ai_annotation_tests;
mod ai_content_tests;
mod chat_finish_reason_tests;
mod chat_message_tests;
mod chat_response_tests;
mod chat_response_update_extensions_tests;
mod chat_response_update_tests;
mod chat_role_tests;
mod citation_annotation_tests;
mod code_interpreter_tool_call_content_tests;
mod code_interpreter_tool_result_content_tests;
mod data_content_tests;
mod error_content_tests;
mod function_call_content_tests;
mod function_result_content_tests;
mod hosted_file_content_tests;
mod hosted_vector_store_content_tests;
mod image_generation_tool_call_content_tests;
mod image_generation_tool_result_content_tests;
mod input_request_content_tests;
mod input_response_content_tests;
mod mcp_server_tool_call_content_tests;
mod support;
mod text_reasoning_content_tests;
mod tool_approval_request_content_tests;
mod tool_approval_response_content_tests;
mod tool_call_content_tests;
mod tool_result_content_tests;
mod uri_content_tests;
mod usage_aggregator_tests;
mod usage_content_tests;
mod usage_details_tests;
mod web_search_tool_call_content_tests;
mod web_search_tool_result_content_tests;

use agent_framework_types::{Content, ContinuationToken, JsonMap};
use serde_json::{Value, json};

/// The date of the .NET tests.
const DATE: &str = "2022-01-01T00:00:00+00:00";

fn map(value: Value) -> JsonMap {
    serde_json::from_value(value).unwrap()
}

fn token() -> ContinuationToken {
    ContinuationToken(map(json!({"bytes": [1, 2, 3]})))
}

fn picture() -> Content {
    Content::uri("data:image/png;base64,aGVsbG8=", None).unwrap()
}
