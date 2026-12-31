use std::sync::{Arc, Mutex};

use agent_framework_core::types::{
    ChatResponse, ErrorKind, FinishReason, FunctionCall, JsonMap, MergeMode, Message, UsageDetails,
};
use agent_framework_core::{ChatClient, ChatOptions};
use agent_framework_engine::{LoopConfig, LoopRequest, ToolLoop};
use agent_framework_transport::{
    Body, BoxFuture, Transport, TransportError, TransportRequest, TransportResponse,
};
use futures_util::StreamExt as _;
use http::{HeaderMap, StatusCode};
use serde_json::{Value, json};

use crate::service::{
    Answer, Server, answer, builder, call, client_of, hello, hello_world, run, stream_answer,
    stream_of, updates, with_tools,
};

fn text(text: &str, more: Value) -> Value {
    answer(json!({"content": text}), more)
}

#[test]
fn test_cmc_streaming() {
    let (updates, _) = stream_of([text("test", json!({}))]);
    let texts: Vec<_> = updates.iter().map(|update| update.text().clone()).collect();
    assert_eq!(texts, ["test"]);
}

fn counted(done: bool) -> Value {
    let counts = json!({
        "done": done,
        "done_reason": "stop",
        "eval_count": 4,
        "prompt_eval_count": 6,
        "created_at": "2024-01-01T00:00:00Z",
    });
    text("test", counts)
}

#[test]
fn test_cmc_streaming_maps_done_reason_and_usage() {
    let (updates, end) = stream_of([counted(true)]);
    let modes = updates[0].contents.iter();
    let modes: Vec<_> = modes
        .map(|content| (content.type_name(), content.merge_mode))
        .collect();
    let expected = [
        ("text", Some(MergeMode::Append)),
        ("usage", Some(MergeMode::Replace)),
    ];
    assert_eq!(modes, expected);
    assert_eq!(end.text(), "test");
    assert_eq!(end.finish_reason, Some(FinishReason::STOP));
    let usage = UsageDetails::new().with(UsageDetails::INPUT, 6);
    let usage = usage
        .with(UsageDetails::OUTPUT, 4)
        .with(UsageDetails::TOTAL, 10);
    assert_eq!(end.usage_details, Some(usage));
}

#[test]
fn test_cmc_streaming_ignores_done_reason_and_usage_before_final_chunk() {
    let (_, end) = stream_of([counted(false)]);
    assert_eq!(end.text(), "test");
    assert_eq!(end.finish_reason, None);
    assert_eq!(end.usage_details, None);
}

#[test]
fn test_cmc_streaming_reasoning() {
    let (updates, _) = stream_of([answer(json!({"thinking": "test"}), json!({}))]);
    let reasoning = updates[0].contents[0].as_reasoning().unwrap();
    assert_eq!(reasoning.text.as_deref(), Some("test"));
}

#[test]
fn test_cmc_streaming_chat_failure() {
    let client = client_of(&Server::new([Answer::Lost("Streaming connection error")]));
    let (_, end) = updates(&client, hello(ChatOptions::default()));
    let error = end.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClient);
    assert!(
        error
            .message()
            .contains("Ollama streaming chat request failed")
    );
    assert!(error.message().contains("Streaming connection error"));
}

#[test]
fn test_cmc_streaming_with_tool_call() {
    let server = Server::new([
        stream_answer([answer(call(), json!({}))]),
        stream_answer([text("test", json!({}))]),
    ]);
    let client = ToolLoop::new(client_of(&server), LoopConfig::default()).unwrap();
    let messages = vec![Message::user("hello world")];
    let request = LoopRequest::new(messages, with_tools(vec![hello_world()]));
    let answer = run(async { client.run(request).finish().await.unwrap() });
    let contents: Vec<_> = answer
        .response
        .messages
        .iter()
        .map(|it| &it.contents[0])
        .collect();
    let call: &FunctionCall = contents[0].as_function_call().unwrap();
    assert_eq!(call.name, "hello_world");
    let arguments = JsonMap::from_iter([("arg1".to_owned(), "value1".into())]);
    assert_eq!(call.arguments_map(), arguments);
    assert_eq!(
        contents[1].as_function_result().unwrap().text(),
        "Hello World"
    );
    assert_eq!(contents[2].as_text(), Some("test"));
    let sent = &server.bodies()[1]["messages"][2];
    let expected = json!({"role": "tool", "content": "Hello World", "tool_name": "hello_world"});
    assert_eq!(*sent, expected);
}

/// A stream with a call, whose last line has this reason.
fn call_then(reason: Value) -> ChatResponse {
    let counts = json!({
        "done": true, "done_reason": reason, "prompt_eval_count": 6, "eval_count": 4,
    });
    stream_of([answer(call(), json!({"done": false})), text("", counts)]).1
}

#[test]
fn test_cmc_streaming_tool_call_finish_reason() {
    let answer = call_then(json!("stop"));
    assert_eq!(answer.finish_reason, Some(FinishReason::TOOL_CALLS));
}

#[test]
fn test_cmc_streaming_tool_call_preserves_terminal_length() {
    let answer = call_then(json!("length"));
    assert_eq!(answer.finish_reason, Some(FinishReason::LENGTH));
}

#[test]
fn test_cmc_streaming_tool_call_with_missing_terminal_finish_reason() {
    let answer = call_then(Value::Null);
    assert_eq!(answer.finish_reason, Some(FinishReason::TOOL_CALLS));
}

/// A server whose body lives as long as the client reads it.
struct Watched(Mutex<Option<Arc<()>>>);

impl Transport for Watched {
    fn send(
        &self,
        _: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        let life = self.0.lock().unwrap().take().unwrap();
        let lines = ["first", "second"].map(|word| text(word, json!({})));
        let parts = lines.map(|line| Ok(format!("{line}\n").into()));
        let parts = futures_util::stream::iter(parts).chain(futures_util::stream::pending());
        let body = Body::stream(parts.inspect(move |_| {
            let _ = &life;
        }));
        let answer = TransportResponse::new(StatusCode::OK, HeaderMap::new(), body);
        Box::pin(async { Ok(answer) })
    }
}

#[test]
fn test_cmc_streaming_closes_sdk_stream_when_consumer_stops_early() {
    let life = Arc::new(());
    let watch = Arc::downgrade(&life);
    let server = Watched(Mutex::new(Some(life)));
    let client = builder().transport(server).build().unwrap();
    run(async {
        let mut stream = client.respond(hello(ChatOptions::default()));
        assert_eq!(stream.next().await.unwrap().unwrap().text(), "first");
        assert!(watch.upgrade().is_some());
        drop(stream);
        assert!(watch.upgrade().is_none());
    });
}
