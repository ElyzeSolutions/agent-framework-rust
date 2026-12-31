//! The tests of .NET that no Python test covers.
#![cfg(test)]
#![expect(
    clippy::needless_pass_by_value,
    reason = "helpers take the result of `json!`, and a reference at each call says nothing"
)]

#[path = "../common/agents.rs"]
#[expect(dead_code, reason = "the tests of Python use more of it")]
mod agents;
mod ai_project_client_extensions_tests;
#[path = "../../../openai/tests/common/answers.rs"]
#[expect(dead_code, reason = "the tests of the crate openai use more of it")]
mod answers;
mod client_headers_extensions_tests;
#[path = "../common/evals.rs"]
#[expect(dead_code, reason = "the tests of Python use more of it")]
mod evals;
mod feature_usage_user_agent_policy_tests;
#[path = "../common/foundry.rs"]
#[expect(dead_code, reason = "the tests of Python use more of it")]
mod foundry;
mod foundry_agent_extensions_tests;
mod foundry_agent_tests;
mod foundry_ai_tool_tests;
mod foundry_chat_client_tests;
mod foundry_chat_client_vector_store_tests;
mod foundry_eval_converter_tests;
mod foundry_evals_tests;
mod foundry_feature_usage_activation_tests;
mod foundry_hosted_request_tests;
mod foundry_memory_provider_tests;
mod foundry_prompt_agent_converter_tests;
mod foundry_toolbox_approval_tests;
mod foundry_toolbox_bearer_token_handler_tests;
mod foundry_toolbox_response_limit_tests;
mod foundry_toolbox_service_tests;
#[path = "../../../mcp/tests/support/gate.rs"]
#[expect(dead_code, reason = "the tests of the crate mcp use it")]
mod gate;
#[path = "../../../mcp/tests/support/http.rs"]
#[expect(dead_code, reason = "the tests of the crate mcp use more of it")]
mod mcp_http;
#[path = "../common/memories.rs"]
mod memories;
mod o_auth_consent_link_policy_tests;
mod project_responses_client_extensions_tests;
#[path = "../../../openai/tests/common/requests.rs"]
#[expect(dead_code, reason = "the tests of the crate openai use more of it")]
mod requests;
mod served_model_policy_tests;
#[path = "../common/stores.rs"]
#[expect(dead_code, reason = "the own tests use more of it")]
mod stores;
mod testable_ai_project_client_tests;
mod toolbox_consent_parser_tests;
#[path = "../common/toolboxes.rs"]
#[expect(dead_code, reason = "the tests of Python use more of it")]
mod toolboxes;
