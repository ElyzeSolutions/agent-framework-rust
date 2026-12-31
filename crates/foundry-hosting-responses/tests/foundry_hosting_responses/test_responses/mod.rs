//! `test_responses.py`

mod agui;
mod citations;
mod items;
mod metadata;
mod searches;
mod test_agent_lifecycle;
mod test_agent_session_persistence;
mod test_background_source_enforcement;
mod test_function_approval_conversion;
mod test_function_approval_round_trip;
mod test_health_check;
mod test_incomplete_finish_reason_surfacing;
mod test_item_to_message;
mod test_multi_turn_mixed_content;
mod test_non_streaming;
mod test_o_auth_consent_surfacing;
mod test_output_item_to_message;
mod test_parallel_request_reads;
mod test_response_failed_surfacing;
mod test_responses_host_server_init;
mod test_serialization_helpers;
mod test_shutdown_handlers;
mod test_streaming;
mod tracker;

use agent_framework_core::ChatOptions;
use agent_framework_core::types::Result;
use agent_framework_foundry_hosting_responses::ResponsesRequest;
use agent_framework_testkit::ActingAgent;

/// The settings that a caller may choose in these tests.
fn settings(request: &ResponsesRequest) -> Result<ChatOptions> {
    let given = request.options()?;
    Ok(ChatOptions {
        temperature: given.temperature,
        top_p: given.top_p,
        max_tokens: given.max_tokens,
        allow_multiple_tool_calls: given.allow_multiple_tool_calls,
        ..ChatOptions::default()
    })
}

fn assert_settings(agent: &ActingAgent, is_parallel: bool) {
    let requests = agent.requests();
    assert_eq!(requests.len(), 1);
    let options = &requests[0].options;
    assert_eq!(options.temperature, Some(0.5));
    assert_eq!(options.top_p, Some(0.9));
    assert_eq!(options.max_tokens, Some(1024));
    assert_eq!(options.allow_multiple_tool_calls, Some(is_parallel));
}
