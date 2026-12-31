use std::collections::BTreeSet;

use agent_framework_core::types::Content;
use agent_framework_hosting::AgentState;
use agent_framework_hosting::web::{WebLimits, agent_path};
use agent_framework_hosting_openai::chat_completions::ChatCompletionsServer;
use agent_framework_testkit::ActingAgent;
use axum::Router;
use serde_json::{Value, json};

use crate::chat::{ask, chat, reasons, said};
use crate::open_ai_responses_conformance_tests::speaker;
use crate::site::{Site, rule};

fn saying(text: &str) -> Site {
    chat(speaker(vec![Content::text(text)]))
}

fn calling(name: &str, arguments: &str) -> Site {
    chat(speaker(vec![Content::function_call(
        "call_1", name, arguments,
    )]))
}

/// The text of a whole answer that ended in order.
fn text(answer: &Value) -> &str {
    let choice = &answer["choices"][0];
    assert_eq!(choice["finish_reason"], "stop", "{answer}");
    choice["message"]["content"].as_str().unwrap()
}

/// Asks for chunks and checks that they say this.
async fn check_streamed(expected: &str) -> Vec<Value> {
    let chunks = saying(expected).chunks(&ask("Test")).await;
    assert_eq!(said(&chunks), expected);
    assert_eq!(reasons(&chunks), ["stop"]);
    chunks
}

async fn check_whole(expected: &str) {
    let answer = saying(expected).complete(&ask("Test")).await;
    assert_eq!(text(&answer), expected);
}

#[tokio::test]
async fn create_chat_completion_streaming_with_simple_message_returns_streaming_updates_async() {
    check_streamed("One Two Three").await;
}

#[tokio::test]
async fn create_chat_completion_with_simple_message_returns_complete_response_async() {
    let site = saying("Hello! How can I help you today?");
    let answer = site.complete(&ask("Hello")).await;
    assert!(answer["id"].as_str().unwrap().starts_with("chatcmpl-"));
    assert_eq!(text(&answer), "Hello! How can I help you today?");
}

#[tokio::test]
async fn create_chat_completion_streaming_with_multiple_chunks_streams_all_content_async() {
    let chunks = check_streamed("This is a test response with multiple words").await;
    let texts = chunks.iter().filter(|chunk| {
        let text = chunk["choices"][0]["delta"]["content"].as_str();
        text.is_some_and(|text| !text.is_empty())
    });
    assert_eq!(texts.count(), 8);
}

#[tokio::test]
async fn create_chat_completion_with_multiple_agents_each_agent_responds_correctly_async() {
    let mut router = Router::new();
    for name in ["agent-one", "agent-two"] {
        let agent = ActingAgent::saying(format!("Response from {name}"));
        let agent = agent.with_info(|info| info.name = Some(name.into()));
        let server = ChatCompletionsServer::new(AgentState::new(agent));
        let routes = server.router(rule(), WebLimits::default());
        router = router.nest(&agent_path(name).unwrap(), routes);
    }
    let site = Site {
        router: Router::new().nest("/v1", router),
        person: "ana",
    };
    for name in ["agent-one", "agent-two"] {
        let path = format!("/{name}/v1/chat/completions");
        let answer = site.post(&path, &ask("Hello")).await.json();
        assert_eq!(text(&answer), format!("Response from {name}"));
    }
}

#[tokio::test]
async fn create_chat_completion_same_agent_streaming_and_non_streaming_both_work_correctly_async() {
    let site = saying("This is the response");
    let whole = site.complete(&ask("Test")).await;
    let chunks = site.chunks(&ask("Test")).await;
    assert_eq!(text(&whole), "This is the response");
    assert_eq!(said(&chunks), "This is the response");
}

#[tokio::test]
async fn create_chat_completion_completed_response_has_correct_finish_reason_async() {
    let answer = saying("Complete").complete(&ask("Test")).await;
    assert_eq!(answer["choices"][0]["finish_reason"], "stop");
    assert!(answer["id"].is_string());
    assert_eq!(text(&answer), "Complete");
}

#[tokio::test]
async fn create_chat_completion_streaming_verify_chunk_sequence_contains_expected_data_async() {
    let chunks = check_streamed("Test response with multiple words").await;
    let delta = |index: usize| &chunks[index]["choices"][0]["delta"];
    assert_eq!(*delta(0), json!({"role": "assistant", "content": ""}));
    for chunk in &chunks[1..chunks.len() - 1] {
        let choice = &chunk["choices"][0];
        assert_eq!(choice["finish_reason"], Value::Null);
        assert_eq!(choice["delta"].get("role"), None);
    }
    assert_eq!(*delta(chunks.len() - 1), json!({}));
}

#[tokio::test]
async fn create_chat_completion_streaming_empty_response_handles_gracefully_async() {
    check_streamed("").await;
}

#[tokio::test]
async fn create_chat_completion_includes_metadata_has_required_fields_async() {
    let answer = saying("Response with metadata")
        .complete(&ask("Test"))
        .await;
    assert_eq!(answer["object"], "chat.completion");
    assert_eq!(answer["model"], "test-model");
    assert!(answer["created"].as_i64().unwrap() > 1_700_000_000);
    text(&answer);
}

#[tokio::test]
async fn create_chat_completion_streaming_long_text_streams_all_content_async() {
    let words: Vec<_> = (1..=100).map(|number| format!("Word{number}")).collect();
    check_streamed(&words.join(" ")).await;
}

#[tokio::test]
async fn create_chat_completion_streaming_single_word_streams_correctly_async() {
    check_streamed("Hello").await;
}

#[tokio::test]
async fn create_chat_completion_streaming_special_characters_preserves_formatting_async() {
    check_streamed("Hello! How are you? I'm fine. 100% great!").await;
}

#[tokio::test]
async fn create_chat_completion_special_characters_preserves_content_async() {
    check_whole("Symbols: @#$%^&*() Quotes: \"Hello\" 'World' Unicode: 你好 🌍").await;
}

#[tokio::test]
async fn create_chat_completion_multiple_sequential_requests_all_succeed_async() {
    let site = saying("Response");
    for number in 0..5 {
        let answer = site.complete(&ask(&format!("Request {number}"))).await;
        assert_eq!(text(&answer), "Response");
    }
}

#[tokio::test]
async fn create_chat_completion_streaming_multiple_sequential_requests_all_stream_correctly_async()
{
    let site = saying("Streaming response");
    for number in 0..3 {
        let chunks = site.chunks(&ask(&format!("Request {number}"))).await;
        assert_eq!(said(&chunks), "Streaming response");
    }
}

#[tokio::test]
async fn create_chat_completion_multiple_requests_generate_unique_ids_async() {
    let site = saying("Response");
    let mut ids = BTreeSet::new();
    for _ in 0..10 {
        ids.insert(site.complete(&ask("Test")).await["id"].to_string());
    }
    assert_eq!(ids.len(), 10);
}

#[tokio::test]
async fn create_chat_completion_streaming_same_request_id_consistent_across_chunks_async() {
    let chunks = check_streamed("Test consistent ID across chunks").await;
    let ids: BTreeSet<_> = chunks
        .iter()
        .map(|chunk| chunk["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids.len(), 1);
    assert!(ids.first().unwrap().starts_with("chatcmpl-"));
}

#[tokio::test]
async fn create_chat_completion_with_system_message_returns_valid_response_async() {
    let agent = speaker(vec![Content::text(
        "I am following the system instructions",
    )]);
    let body = json!({"messages": [
        {"role": "system", "content": "You must respond in a specific way"},
        {"role": "user", "content": "Hello"},
    ]});
    let answer = chat(agent.clone()).complete(&body).await;
    assert_eq!(text(&answer), "I am following the system instructions");
    assert_eq!(
        agent.inputs(),
        [["You must respond in a specific way", "Hello"]]
    );
}

#[tokio::test]
async fn create_chat_completion_newlines_preserves_formatting_async() {
    check_whole("Line 1\nLine 2\nLine 3").await;
}

#[tokio::test]
async fn create_chat_completion_streaming_newlines_preserves_formatting_async() {
    check_streamed("First line\nSecond line\nThird line").await;
}

#[tokio::test]
async fn create_chat_completion_with_conversation_history_returns_valid_response_async() {
    let agent = speaker(vec![Content::text("3 plus 3 equals 6")]);
    let body = json!({"messages": [
        {"role": "user", "content": "What is 2+2?"},
        {"role": "assistant", "content": "2+2 equals 4"},
        {"role": "user", "content": "What about 3+3?"},
    ]});
    let answer = chat(agent.clone()).complete(&body).await;
    assert_eq!(text(&answer), "3 plus 3 equals 6");
    assert_eq!(agent.inputs()[0].len(), 3);
}

#[tokio::test]
async fn create_chat_completion_includes_usage_has_token_counts_async() {
    let answer = saying("Response with usage information")
        .complete(&ask("Test"))
        .await;
    let usage = &answer["usage"];
    assert_eq!(
        [
            &usage["prompt_tokens"],
            &usage["completion_tokens"],
            &usage["total_tokens"]
        ],
        [13, 30, 43]
    );
}

#[tokio::test]
async fn create_chat_completion_with_function_call_returns_tool_calls_async() {
    let site = calling("get_weather", r#"{"location":"Seattle"}"#);
    let answer = site.complete(&ask("What's the weather?")).await;
    let choice = &answer["choices"][0];
    assert_eq!(choice["finish_reason"], "tool_calls");
    let call = json!({"id": "call_1", "type": "function", "function": {
        "name": "get_weather", "arguments": r#"{"location":"Seattle"}"#,
    }});
    assert_eq!(choice["message"]["tool_calls"], json!([call]));
}

#[tokio::test]
async fn create_chat_completion_streaming_with_function_call_streams_tool_calls_async() {
    let site = calling("calculate", r#"{"expression":"2+2"}"#);
    let chunks = site.chunks(&ask("Calculate 2+2")).await;
    assert_eq!(reasons(&chunks), ["tool_calls"]);
    let call = json!({"index": 0, "id": "call_1", "type": "function", "function": {
        "name": "calculate", "arguments": r#"{"expression":"2+2"}"#,
    }});
    let delta = &chunks[chunks.len() - 2]["choices"][0]["delta"];
    assert_eq!(*delta, json!({"tool_calls": [call]}));
}
