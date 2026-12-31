use agent_framework_core::types::{AgentResponse, FinishReason, Message, Role, UsageDetails};
use agent_framework_hosting_openai::chat_completions::{CompletionHead, completion_from_run};
use agent_framework_hosting_openai::responses::{ResponseHead, responses_from_run};
use serde_json::{Value, json};

const TEXT: &str = "This is a test response.";

fn answer() -> AgentResponse {
    AgentResponse::new(vec![Message::new(Role::ASSISTANT, vec![TEXT.into()])])
}

/// In .NET the answer gives its id and its time. Here the server knows them, so they come from the head.
#[test]
fn as_open_ai_chat_completion_with_non_chat_completion_raw_representation_converts_chat_response() {
    let mut answer = answer();
    answer.finish_reason = Some(FinishReason::LENGTH);
    let usage = UsageDetails::new().with(UsageDetails::INPUT, 7);
    let usage = usage.with(UsageDetails::OUTPUT, 3);
    answer.usage_details = Some(usage.with(UsageDetails::TOTAL, 10));
    let head = CompletionHead {
        id: "chatcmpl_fallback".to_owned(),
        created: 1_700_000_000,
        ..CompletionHead::new("agent")
    };
    let result = completion_from_run(&answer, &head).unwrap();
    assert_eq!(result["id"], "chatcmpl_fallback");
    assert_eq!(result["created"], 1_700_000_000);
    let [choice] = &result["choices"].as_array().unwrap()[..] else {
        panic!("one choice: {result}");
    };
    assert_eq!(choice["finish_reason"], "length");
    assert_eq!(choice["message"]["content"], TEXT);
    let count = |name: &str| result["usage"][name].clone();
    let counts = ["prompt_tokens", "completion_tokens", "total_tokens"].map(count);
    assert_eq!(counts, [json!(7), json!(3), json!(10)]);
}

#[test]
fn as_open_ai_response_with_non_response_result_raw_representation_converts_chat_response() {
    let head = ResponseHead::new("resp_fallback", None);
    let result: Value = responses_from_run(&answer(), &head).unwrap().into();
    assert_eq!(result["id"], "resp_fallback");
    let [message] = &result["output"].as_array().unwrap()[..] else {
        panic!("one message: {result}");
    };
    assert_eq!(message["role"], "assistant");
    let [content] = &message["content"].as_array().unwrap()[..] else {
        panic!("one text: {message}");
    };
    assert_eq!(content["text"], TEXT);
}
