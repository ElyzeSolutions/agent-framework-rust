use std::sync::{Arc, Mutex};

use agent_framework_core::types::{
    ChatResponseUpdate, Content, FinishReason, MergeMode, UsageDetails,
};
use agent_framework_core::{ChatClient, ChatOptions};
use agent_framework_transport::{
    Body, BoxFuture, Transport, TransportError, TransportRequest, TransportResponse,
};
use futures_util::StreamExt as _;
use http::{HeaderMap, StatusCode};
use serde_json::{Value, json};

use crate::service::{answer, builder, hello, middle, run, stream_of, types};

fn hello_world() -> [Value; 2] {
    [
        middle(json!([{"text": "Hello "}])),
        answer(json!([{"text": "world!"}])),
    ]
}

#[test]
fn test_unmapped_finish_reason_still_attaches_usage_on_streamed_final_chunk() {
    let [first, mut last] = hello_world();
    last["candidates"][0]["finishReason"] = "TOO_MANY_TOOL_CALLS".into();
    let (updates, _) = stream_of([first, last]);
    let last = updates.last().unwrap();
    assert_eq!(last.finish_reason, Some("TOO_MANY_TOOL_CALLS".into()));
    assert_eq!(types(&last.contents), ["text", "usage"]);
    let mode = |content: &Content| match content.type_name() {
        "text" => content.merge_mode == Some(MergeMode::Append),
        _ => content.merge_mode == Some(MergeMode::Replace),
    };
    assert!(updates.iter().flat_map(|update| &update.contents).all(mode));
}

#[test]
fn test_streaming_yields_text_chunks() {
    let (updates, _) = stream_of(hello_world());
    let texts: Vec<_> = updates.iter().map(ChatResponseUpdate::text).collect();
    assert_eq!(texts, ["Hello ", "world!"]);
}

#[test]
fn test_streaming_function_call_emitted_immediately() {
    let call = json!([{"functionCall": {"id": "call-1", "name": "search", "args": {"q": "test"}}}]);
    let (updates, _) = stream_of([middle(call), answer(json!([{"text": "Done"}]))]);
    assert_eq!(types(&updates[0].contents), ["function_call"]);
    assert_eq!(
        updates[0].contents[0].as_function_call().unwrap().name,
        "search"
    );
}

#[test]
fn test_streaming_finish_reason_only_on_last_chunk() {
    let (updates, _) = stream_of(hello_world());
    assert_eq!(updates[0].finish_reason, None);
    assert_eq!(updates[1].finish_reason, Some(FinishReason::STOP));
}

#[test]
fn test_streaming_usage_only_on_final_chunk() {
    let (updates, _) = stream_of(hello_world());
    assert_eq!(types(&updates[0].contents), ["text"]);
    assert_eq!(types(&updates[1].contents), ["text", "usage"]);
}

#[test]
fn test_streaming_get_final_response() {
    let (_, end) = stream_of(hello_world());
    assert_eq!(end.messages[0].text(), "Hello world!");
    assert_eq!(end.messages[0].contents.len(), 1);
    assert_eq!(end.finish_reason, Some(FinishReason::STOP));
    let usage = end.usage_details.unwrap();
    assert_eq!(usage.get(UsageDetails::INPUT), Some(10));
    assert_eq!(usage.get(UsageDetails::OUTPUT), Some(5));
}

#[test]
fn test_streaming_updates_have_assistant_role() {
    let (updates, _) = stream_of(hello_world());
    assert!(
        updates
            .iter()
            .all(|update| update.role.as_ref().unwrap() == "assistant")
    );
}

/// A service whose body lives as long as the client reads it.
struct Watched(Mutex<Option<Arc<()>>>);

impl Transport for Watched {
    fn send(
        &self,
        _: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        let life = self.0.lock().unwrap().take().unwrap();
        let events = [
            middle(json!([{"text": "first"}])),
            middle(json!([{"text": "second"}])),
        ];
        let parts = events.map(|event| Ok(format!("data: {event}\n\n").into()));
        let parts = futures_util::stream::iter(parts).chain(futures_util::stream::pending());
        let body = Body::stream(parts.inspect(move |_| {
            let _ = &life;
        }));
        let answer = TransportResponse::new(StatusCode::OK, HeaderMap::new(), body);
        Box::pin(async { Ok(answer) })
    }
}

#[test]
fn test_streaming_closes_sdk_stream_when_consumer_stops_early() {
    let life = Arc::new(());
    let watch = Arc::downgrade(&life);
    let service = Watched(Mutex::new(Some(life)));
    let client = builder().model("m").transport(service).build().unwrap();
    run(async {
        let mut stream = client.respond(hello(ChatOptions::default()));
        assert_eq!(stream.next().await.unwrap().unwrap().text(), "first");
        assert!(watch.upgrade().is_some());
        drop(stream);
        assert!(watch.upgrade().is_none());
    });
}
