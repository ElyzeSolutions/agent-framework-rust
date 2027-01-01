//! Streams of the Chat Completions API that end badly or are unusual.

use std::sync::Arc;

use agent_framework_core::types::{Content, ContentKind, Message, Result};
use agent_framework_core::{ChatOptions, Delivery};
use agent_framework_openai::completions::OpenAiChatCompletionClient;
use agent_framework_openai::request::OpenAi;
use agent_framework_openai::response::{AnswerFacts, Interrupted};
use agent_framework_transport::{
    Body, BoxFuture, Transport, TransportError, TransportRequest, TransportResponse,
};
use bytes::Bytes;
use futures_util::{StreamExt as _, stream};
use http::{HeaderMap, StatusCode};
use serde_json::{Value, json};

use crate::answers::Read;
use crate::completions::{
    builder, choice, chunk, completion, delta, events, message, read, stream_of, written,
};
use crate::completions::{stream as streamed, stream_with};

fn end(reason: &str) -> Value {
    choice(json!({"delta": {}, "finish_reason": reason}))
}

/// The body of a stream without the last mark.
fn without_mark(chunks: &[Value]) -> String {
    events(chunks).replace("data: [DONE]\n\n", "")
}

fn text(text: &str) -> Value {
    delta(json!({"role": "assistant", "content": text}))
}

#[test]
fn an_answer_without_an_end_is_an_error() {
    let read = stream_with(OpenAi, without_mark(&[text("a"), text("b")]));
    assert_eq!(read.updates.len(), 2);
    let interrupted: &Interrupted = read.error().detail().unwrap();
    assert_eq!(interrupted.response_id.as_deref(), Some("test-chunk"));
    assert_eq!(interrupted.events, 2);
}

/// Some services send no last mark. The reason of the end is enough.
#[test]
fn a_reason_ends_an_answer_too() {
    let read = stream_with(OpenAi, without_mark(&[text("a"), end("stop")]));
    assert_eq!(read.answer().text(), "a");
}

/// Sends one part of a body and then something else.
struct Parts(Arc<dyn Fn() -> Body + Send + Sync>);

impl Transport for Parts {
    fn send(
        &self,
        _: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        let mut headers = HeaderMap::new();
        headers.insert("x-request-id", "req_1".parse().unwrap());
        let answer = TransportResponse::new(StatusCode::OK, headers, (self.0)());
        Box::pin(async { Ok(answer) })
    }
}

fn client(body: impl Fn() -> Body + Send + Sync + 'static) -> OpenAiChatCompletionClient {
    let parts = Parts(Arc::new(body));
    let builder = builder().model("test-model").transport(parts);
    builder.build().unwrap()
}

/// Some services keep the connection open after the last mark.
#[test]
fn the_answer_does_not_wait_for_the_end_of_the_body() {
    let client = client(|| {
        let first = Bytes::from(events(&[text("a")]));
        Body::stream(stream::iter([Ok(first)]).chain(stream::pending()))
    });
    let read = stream_of(&client);
    assert_eq!(read.answer().text(), "a");
    let facts: &AnswerFacts = read.updates[0].raw.get().unwrap();
    assert_eq!(facts.headers["x-request-id"], "req_1");
}

#[test]
fn an_error_in_a_stream_is_an_error() {
    let details = json!({"message": "overloaded", "code": "busy"});
    for body in [
        format!("data: {}\n\n", json!({"error": details})),
        format!("event: error\ndata: {details}\n\n"),
        "event: error\ndata: overloaded\n\n".to_owned(),
    ] {
        let read = stream_with(OpenAi, format!("{}{body}", without_mark(&[text("a")])));
        assert_eq!(read.updates.len(), 1);
        let error = read.error().to_string();
        assert!(error.contains("overloaded"), "{error}");
    }
}

fn calls(read: &Read) -> Vec<(String, String, Value)> {
    let contents = read.contents();
    let calls = contents.iter().filter_map(Content::as_function_call);
    calls
        .map(|it| {
            let arguments = Value::Object(it.arguments_map());
            (it.call_id.clone(), it.name.clone(), arguments)
        })
        .collect()
}

fn piece(call: Value) -> Value {
    delta(json!({"tool_calls": [call]}))
}

/// Some services give each call the number 0.
#[test]
fn a_new_id_and_a_name_start_a_new_call() {
    let start = |id: &str, name: &str| {
        let function = json!({"name": name, "arguments": "{}"});
        piece(json!({"index": 0, "id": id, "function": function}))
    };
    let read = streamed(&[start("c1", "f"), start("c2", "g"), end("tool_calls")]);
    let expected = [
        ("c1".into(), "f".into(), json!({})),
        ("c2".into(), "g".into(), json!({})),
    ];
    assert_eq!(calls(&read), expected);
}

/// Some services repeat the id, or send a new one in each piece. Only the first piece has the name.
#[test]
fn a_repeated_id_does_not_start_a_new_call() {
    for second in ["c1", "other", ""] {
        let first = json!({"name": "f", "arguments": "{\"a\":"});
        let read = streamed(&[
            piece(json!({"index": 0, "id": "c1", "function": first})),
            piece(json!({"index": 0, "id": second, "function": {"arguments": "1}"}})),
            end("tool_calls"),
        ]);
        let expected = [("c1".into(), "f".into(), json!({"a": 1}))];
        assert_eq!(calls(&read), expected, "{second}");
    }
}

/// The service sends each piece of the reasoning one time, and it wants all of them back. Python keeps only the last one.
#[test]
fn all_pieces_of_the_reasoning_are_in_the_final_answer() {
    let piece = |text: &str| delta(json!({"reasoning_details": [{"index": 0, "text": text}]}));
    let read = streamed(&[piece("one"), piece("two"), text("a"), end("stop")]);
    let contents = read.contents();
    let data = contents
        .iter()
        .filter_map(|it| it.as_reasoning()?.protected_data.as_deref());
    let data: Vec<Value> = data.map(|it| serde_json::from_str(it).unwrap()).collect();
    let all = json!([{"index": 0, "text": "one"}, {"index": 0, "text": "two"}]);
    assert_eq!(data, [all]);
}

/// Some services send another id in each piece. It is still one message.
#[test]
fn a_new_id_in_each_piece_does_not_split_the_answer() {
    let with_id = |id: &str, word: &str| {
        let mut chunk = text(word);
        chunk["id"] = id.into();
        chunk
    };
    let read = streamed(&[with_id("", "a"), with_id("1", "b"), with_id("2", "c")]);
    assert_eq!(read.answer().messages.len(), 1);
    assert_eq!(read.answer().text(), "abc");
    assert_eq!(read.answer().response_id.as_deref(), Some("1"));
}

/// A field of an odd type is like no field. The text must not be lost.
#[test]
fn odd_fields_do_not_stop_an_answer() {
    let odd = json!({"id": 5, "model": null, "created": "now", "system_fingerprint": 1});
    let mut body = completion(json!({"content": "a", "tool_calls": null}));
    body.as_object_mut()
        .unwrap()
        .extend(odd.as_object().unwrap().clone());
    let answer = read(&body).unwrap();
    assert_eq!(answer.text(), "a");
    assert_eq!(answer.response_id, None);
    assert_eq!(answer.model.as_deref(), Some("test-model"));

    let mut piece = text("a");
    piece
        .as_object_mut()
        .unwrap()
        .extend(odd.as_object().unwrap().clone());
    let read = streamed(&[piece, chunk(json!({"choices": null, "usage": 5}))]);
    assert_eq!(read.answer().text(), "a");
}

#[test]
fn a_body_without_choices_is_an_error() {
    for body in [json!({}), json!({"choices": 5}), json!([]), json!("page")] {
        assert!(read(&body).is_err(), "{body}");
    }
    let empty = read(&json!({"choices": []})).unwrap();
    assert_eq!(empty.messages, []);
}

fn custom(input: &str) -> Value {
    json!({"id": "call_1", "type": "custom", "custom": {"name": "shell", "input": input}})
}

/// The calls in the property of each content that nobody knows.
fn unknown(message: &Message) -> Vec<Value> {
    let contents = message.contents.iter();
    let contents = contents.filter(|it| matches!(it.kind, ContentKind::Other(_)));
    let calls = contents.map(|it| it.additional_properties["openai"]["tool_call"].clone());
    calls.collect()
}

/// The program can run a tool that is no function. It must see the call, and the service must get it back before the result.
#[test]
fn an_unknown_call_comes_as_a_content_and_goes_back() {
    let function =
        json!({"id": "call_2", "type": "function", "function": {"name": "f", "arguments": "{}"}});
    let calls = json!([custom("ls"), function]);
    let message = message(json!({"content": "Wait.", "tool_calls": calls}));
    assert_eq!(unknown(&message), [custom("ls")]);
    // A saved session keeps it.
    let saved = serde_json::to_string(&message).unwrap();
    let message: Message = serde_json::from_str(&saved).unwrap();
    let result = Message::tool(vec![Content::function_result("call_1", "a.txt")]);
    let sent = written(&crate::completions::client(), &[message, result]);
    assert_eq!(sent[0]["content"], "Wait.");
    assert_eq!(sent[0]["tool_calls"], calls);
    assert_eq!(sent[1]["tool_call_id"], "call_1");
}

/// A part of a call is of no use, so the content comes one time, at the end.
#[test]
fn the_pieces_of_an_unknown_call_become_one_content() {
    let piece = |index: i64, mut call: Value| {
        call["index"] = index.into();
        delta(json!({"tool_calls": [call]}))
    };
    let more = |text: &str| json!({"custom": {"input": text}});
    let second =
        json!({"id": "call_2", "type": "custom", "custom": {"name": "shell", "input": "p"}});
    let mut complete = second.clone();
    complete["custom"]["input"] = "pwd".into();
    // The second time, the service gives both calls the number 0.
    for index in [1, 0] {
        let mut chunks = vec![
            piece(0, custom("")),
            piece(0, more("l")),
            piece(0, more("s")),
            piece(index, second.clone()),
            piece(index, more("wd")),
        ];
        for has_reason in [true, false] {
            if !has_reason {
                chunks.pop();
            }
            if has_reason {
                chunks.push(end("tool_calls"));
            }
            let read = streamed(&chunks);
            let [message] = read.answer().messages.as_slice() else {
                panic!("{:?}", read.answer().messages)
            };
            assert_eq!(unknown(message), [custom("ls"), complete.clone()]);
            let updates = read.updates.iter().flat_map(|it| &it.contents);
            assert_eq!(updates.count(), if has_reason { 2 } else { 0 });
        }
    }
}

/// Pieces of a function without a name or a kind are not an unknown call.
#[test]
fn an_incomplete_call_of_a_function_is_not_unknown() {
    for call in [json!({"index": 0}), json!({"index": 0, "type": "function"})] {
        let read = streamed(&[delta(json!({"tool_calls": [call]})), end("stop")]);
        assert!(
            read.answer()
                .messages
                .iter()
                .all(|it| it.contents.is_empty())
        );
    }
}

/// The pieces of a second answer would end or mix into the first one.
#[test]
fn a_stream_has_one_answer() {
    let request = |delivery| {
        let options = ChatOptions {
            extra: crate::requests::map(json!({"n": 2})),
            ..ChatOptions::default()
        };
        crate::requests::hello(options).with_delivery(delivery)
    };
    let client = crate::completions::client();
    let error = client.prepare(&request(Delivery::Streamed)).unwrap_err();
    assert!(error.message().contains("`n` must be 1"), "{error}");
    client.prepare(&request(Delivery::Whole)).unwrap();
}

/// A service can send more answers than asked for. The end of one of them is not the end of the other one.
#[test]
fn the_end_of_one_answer_does_not_complete_the_other() {
    let other = |index: u32, reason: Value| {
        choice(json!({"index": index, "delta": {"content": "x"}, "finish_reason": reason}))
    };
    let open = [other(0, json!(null)), other(1, json!("stop"))];
    let read = stream_with(OpenAi, without_mark(&open));
    assert!(read.error().detail::<Interrupted>().is_some());
    let both = [other(0, json!("stop")), other(1, json!("stop"))];
    stream_with(OpenAi, without_mark(&both)).answer();
}
