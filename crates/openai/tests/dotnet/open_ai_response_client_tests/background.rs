//! Answers that the service writes in the background.

use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, ContinuationToken, FinishReason, MergeMode, Message,
};
use agent_framework_core::{ChatClient as _, ChatOptions, ChatRequest, Delivery};
use futures_util::StreamExt as _;
use http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::requests::{Service, client_of, hello, map, open, run};

const ID: &str = "resp_68d40dc671a0819cb0ee920078333451029e611c3cc4a34b";
const ITEM: &str = "msg_68d40dcb2d34819c88f5d6a8ca7b0308029e611c3cc4a34b";
const TEXT: &str = "Hello! How can I assist you today?";

/// All 18 events. The number of an event is its place.
fn events() -> Vec<Value> {
    let answer = |status: &str, output: Value, usage: Value| {
        json!({
            "id": ID,
            "object": "response",
            "created_at": 1_758_727_622,
            "status": status,
            "background": true,
            "model": "gpt-4o-2024-08-06",
            "store": true,
            "output": output,
            "usage": usage,
        })
    };
    let part = |text: &str| json!({"type": "output_text", "text": text, "logprobs": [], "annotations": []});
    let item = |status: &str, content: Value| {
        json!({
            "type": "message",
            "id": ITEM,
            "role": "assistant",
            "status": status,
            "content": content,
        })
    };
    let letters = [
        "Hello", "!", " How", " can", " I", " assist", " you", " today", "?",
    ];
    let mut events = vec![
        json!({"type": "response.created", "response": answer("queued", json!([]), json!(null))}),
        json!({"type": "response.queued", "response": answer("queued", json!([]), json!(null))}),
        json!({"type": "response.in_progress", "response": answer("in_progress", json!([]), json!(null))}),
        json!({"type": "response.output_item.added", "item": item("in_progress", json!([]))}),
        json!({"type": "response.content_part.added", "part": part("")}),
    ];
    let letters = letters.map(
        |letters| json!({"type": "response.output_text.delta", "delta": letters, "logprobs": []}),
    );
    events.extend(letters);
    let output = item("completed", json!([part(TEXT)]));
    let usage = json!({"input_tokens": 8, "output_tokens": 10, "total_tokens": 18});
    events.extend([
        json!({"type": "response.output_text.done", "text": TEXT, "logprobs": []}),
        json!({"type": "response.content_part.done", "part": part(TEXT)}),
        json!({"type": "response.output_item.done", "item": output}),
        json!({"type": "response.completed", "response": answer("completed", json!([output]), usage)}),
    ]);
    for (number, event) in (0..).zip(&mut events) {
        let event = event.as_object_mut().unwrap();
        event.insert("sequence_number".into(), json!(number));
        if !event.contains_key("response") {
            event.insert("output_index".into(), json!(0));
        }
        if event
            .keys()
            .any(|key| matches!(key.as_str(), "part" | "delta" | "text"))
        {
            event.insert("item_id".into(), json!(ITEM));
            event.insert("content_index".into(), json!(0));
        }
    }
    events
}

fn service(events: &[Value]) -> Service {
    let events = events.iter().map(|event| format!("data: {event}\n\n"));
    Service::with_text(StatusCode::OK, events.collect())
}

fn read(service: &Service, request: ChatRequest) -> (Vec<ChatResponseUpdate>, ChatResponse) {
    let client = client_of(service);
    run(async {
        let mut stream = client.respond(request.with_delivery(Delivery::Streamed));
        let mut updates = Vec::new();
        while let Some(update) = stream.next().await {
            updates.push(update.unwrap());
        }
        (updates, stream.finish().await.unwrap())
    })
}

/// Checks that each update but the last one has the number of its event.
fn check_positions(updates: &[ChatResponseUpdate], first: u64) {
    let (last, others) = updates.split_last().unwrap();
    for (number, update) in (first..).zip(others) {
        let token = update.continuation_token.as_ref().unwrap();
        assert_eq!(token.0["response_id"], ID);
        assert_eq!(token.0["sequence_number"], number);
        assert_eq!(update.finish_reason, None);
    }
    assert_eq!(last.continuation_token, None);
    assert_eq!(last.finish_reason, Some(FinishReason::STOP));
}

fn texts(updates: &[ChatResponseUpdate]) -> String {
    updates.iter().map(ChatResponseUpdate::text).collect()
}

#[test]
fn get_streaming_response_async_background_responses() {
    let service = service(&events());
    let (updates, answer) = read(&service, hello(open(json!({"background": true}))));
    let body = service.body();
    assert_eq!(body["background"], true);
    assert_eq!(body["stream"], true);

    assert_eq!(updates.len(), 18);
    check_positions(&updates, 0);
    assert_eq!(texts(&updates), TEXT);
    assert_eq!(answer.text(), TEXT);
    assert_eq!(answer.response_id.as_deref(), Some(ID));
    assert_eq!(answer.conversation_id.as_deref(), Some(ID));
    assert_eq!(answer.model.as_deref(), Some("gpt-4o-2024-08-06"));
    assert_eq!(answer.continuation_token, None);
}

#[test]
fn get_streaming_response_async_background_responses_stream_resumption() {
    let all = events();
    let service = service(&all[10..]);
    let token = ContinuationToken(map(json!({"response_id": ID, "sequence_number": 9})));
    let options = ChatOptions {
        continuation_token: Some(token),
        ..ChatOptions::default()
    };
    let (updates, answer) = read(&service, ChatRequest::new(Vec::<Message>::new(), options));
    let request = service.request();
    assert_eq!(request.method, Method::GET);
    assert_eq!(
        request.path,
        format!("responses/{ID}?stream=true&starting_after=9")
    );

    assert_eq!(updates.len(), 8);
    check_positions(&updates, 10);
    // The first stream had "Hello! How can I". This one has the rest, and then the whole text in its place.
    let (letters, end) = updates.split_at(4);
    assert_eq!(texts(letters), " assist you today?");
    assert_eq!(end[0].text(), TEXT);
    assert_eq!(end[0].contents[0].merge_mode, Some(MergeMode::Replace));
    assert_eq!(texts(&end[1..]), "");
    assert_eq!(answer.text(), TEXT);
}

/// Only work that goes on gives a token for the next question.
#[test]
fn get_response_async_background_responses_polling_call() {
    for (status, is_open) in [
        ("queued", true),
        ("in_progress", true),
        ("completed", false),
        ("cancelled", false),
        ("failed", false),
        ("incomplete", false),
    ] {
        let text = json!({"type": "output_text", "text": TEXT, "annotations": []});
        let item = json!({"type": "message", "id": ITEM, "role": "assistant", "content": [text]});
        let output = if is_open { json!([]) } else { json!([item]) };
        let service = Service::with(
            StatusCode::OK,
            &json!({
                "id": ID,
                "object": "response",
                "created_at": 1_758_712_522,
                "status": status,
                "background": true,
                "model": "gpt-4o-mini-2024-07-18",
                "output": output,
            }),
        );
        let token = ContinuationToken(map(json!({"response_id": ID})));
        let options = ChatOptions {
            continuation_token: Some(token.clone()),
            ..open(json!({"background": true}))
        };
        let request = ChatRequest::new(Vec::<Message>::new(), options);
        let request = request.with_delivery(Delivery::Whole);
        let answer = crate::requests::send(&client_of(&service), request).unwrap();

        let sent = service.request();
        assert_eq!(sent.method, Method::GET);
        assert_eq!(sent.path, format!("responses/{ID}"));
        assert!(sent.body.is_empty());
        assert_eq!(answer.response_id.as_deref(), Some(ID), "{status}");
        let wanted = is_open.then_some(token);
        assert_eq!(answer.continuation_token, wanted, "{status}");
        assert_eq!(answer.text(), if is_open { "" } else { TEXT }, "{status}");
    }
}
