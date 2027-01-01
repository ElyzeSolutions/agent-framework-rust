//! Answers in several pieces, and streams that break.

use std::time::{Duration, Instant};

use agent_framework_core::types::{ErrorKind, FinishReason, UsageDetails};
use agent_framework_core::{ChatClient, ChatOptions, StopToken, is_local_call};
use agent_framework_testkit::check_no_local_call;
use agent_framework_transport::TransportErrorKind;
use http::StatusCode;
use serde_json::{Value, json};

use crate::service::{
    Answer, Service, answer, ask, client_of, hello, middle, open, run, send, stream_of, updates,
    whole, with,
};

/// A piece of an answer. Another one follows, when there is a token.
fn piece(text: &str, token: Option<&str>, reason: Option<&str>) -> Value {
    let mut answer = middle(json!([{"text": text}]));
    let candidate = answer["candidates"][0].as_object_mut().unwrap();
    if let Some(token) = token {
        candidate.insert("continuationToken".into(), token.into());
    }
    if let Some(reason) = reason {
        candidate.insert("finishReason".into(), reason.into());
    }
    let tokens = json!({"promptTokenCount": 10, "candidatesTokenCount": 2, "totalTokenCount": 12});
    answer["usageMetadata"] = tokens;
    answer
}

fn body(answer: Value) -> Answer {
    Answer::Body(StatusCode::OK, answer.to_string())
}

fn broken(events: Vec<Value>) -> Answer {
    Answer::Events(events, Some(TransportErrorKind::Interrupted))
}

/// The tokens that the client sent.
fn tokens(service: &Service) -> Vec<Value> {
    let bodies = service.bodies().into_iter();
    bodies
        .map(|body| body["continuationToken"].clone())
        .collect()
}

fn output(usage: Option<UsageDetails>) -> Option<i64> {
    usage.unwrap().get(UsageDetails::OUTPUT)
}

#[test]
fn the_pieces_of_a_whole_answer_become_one_message() {
    let service = Service::new([
        body(piece("one ", Some("a"), None)),
        body(piece("two ", Some("b"), Some("CONTINUATION"))),
        body(piece("three", None, Some("STOP"))),
    ]);
    let answer = ask(&service, ChatOptions::default()).unwrap();
    assert_eq!(answer.messages.len(), 1);
    assert_eq!(answer.text(), "one two three");
    assert_eq!(answer.finish_reason, Some(FinishReason::STOP));
    assert_eq!(output(answer.usage_details), Some(6));
    assert_eq!(tokens(&service), [Value::Null, json!("a"), json!("b")]);
}

#[test]
fn the_pieces_of_a_stream_become_one_message() {
    let service = Service::new([
        Answer::Events(vec![piece("one ", Some("a"), Some("CONTINUATION"))], None),
        Answer::Events(vec![piece("two", None, Some("STOP"))], None),
    ]);
    let (updates, end) = updates(&client_of(&service), hello(ChatOptions::default()));
    let reasons: Vec<_> = updates
        .iter()
        .map(|update| update.finish_reason.clone())
        .collect();
    assert_eq!(reasons, [None, Some(FinishReason::STOP)]);
    let end = end.unwrap();
    assert_eq!(end.text(), "one two");
    assert_eq!(output(end.usage_details), Some(4));
}

#[test]
fn a_program_can_ask_for_the_first_piece_only() {
    let service = Service::new([body(piece("one", Some("a"), None))]);
    let answer = ask(&service, open(json!({"automatic_continuation": false}))).unwrap();
    assert_eq!(answer.text(), "one");
    let sent = service.request().body;
    assert!(!String::from_utf8_lossy(&sent).contains("ontinuation"));
}

/// The stream goes on after the last text that arrived, and no text comes a second time.
#[test]
fn a_broken_stream_goes_on_from_its_last_token() {
    let service = Service::new([
        broken(vec![
            piece("one ", Some("a"), None),
            piece("two ", Some("b"), None),
        ]),
        Answer::Lost,
        broken(vec![]),
        Answer::Events(vec![piece("three", None, Some("STOP"))], None),
    ]);
    let end = send(&client_of(&service), hello(ChatOptions::default())).unwrap();
    assert_eq!(end.text(), "one two three");
    assert_eq!(
        tokens(&service),
        [Value::Null, json!("b"), json!("b"), json!("b")]
    );
}

#[test]
fn a_stream_that_breaks_again_and_again_ends_with_the_error() {
    let mut answers = vec![broken(vec![piece("one", Some("a"), None)])];
    answers.extend((0..9).map(|_| Answer::Lost));
    let service = Service::new(answers);
    let (updates, end) = updates(&client_of(&service), hello(ChatOptions::default()));
    assert_eq!(updates.len(), 1);
    assert_eq!(end.unwrap_err().kind(), ErrorKind::ChatClient);
    assert_eq!(service.requests().len(), 4);
}

/// A refusal does not change when the client asks again.
#[test]
fn a_refusal_ends_a_broken_stream_at_once() {
    let refusal = json!({"error": {"message": "wrong token"}}).to_string();
    let service = Service::new([
        broken(vec![piece("one", Some("a"), None)]),
        Answer::Body(StatusCode::BAD_REQUEST, refusal),
    ]);
    let end = send(&client_of(&service), hello(ChatOptions::default()));
    assert_eq!(end.unwrap_err().kind(), ErrorKind::ChatClientInvalidRequest);
    assert_eq!(service.requests().len(), 2);
}

/// The text after the token would be lost without a word.
#[test]
fn a_stream_that_breaks_after_a_text_without_a_token_ends_with_the_error() {
    let service = Service::new([broken(vec![
        piece("one ", Some("a"), None),
        piece("two", None, None),
    ])]);
    let end = send(&client_of(&service), hello(ChatOptions::default()));
    assert_eq!(end.unwrap_err().kind(), ErrorKind::ChatClient);
    assert_eq!(service.requests().len(), 1);
}

#[test]
fn a_stream_that_breaks_after_its_end_is_complete() {
    let service = Service::new([broken(vec![answer(json!([{"text": "done"}]))])]);
    let end = send(&client_of(&service), hello(ChatOptions::default())).unwrap();
    assert_eq!(end.text(), "done");
}

/// Some gateways answer without a stream.
#[test]
fn an_answer_in_one_body_is_read_as_a_stream() {
    let whole = answer(json!([{"text": "done"}]));
    let list = json!([
        middle(json!([{"text": "do"}])),
        answer(json!([{"text": "ne"}]))
    ]);
    for body in [whole, list] {
        let client = client_of(&Service::whole(body));
        let end = send(&client, hello(ChatOptions::default())).unwrap();
        assert_eq!(end.text(), "done");
        assert_eq!(end.finish_reason, Some(FinishReason::STOP));
    }
}

#[test]
fn hostile_answers_end_with_an_error_or_with_nothing() {
    for hostile in [
        json!([]),
        json!("text"),
        json!({"candidates": {"0": 1}}),
        json!({"candidates": [7]}),
        json!({"candidates": [{"content": []}]}),
        json!({"candidates": [{"content": {"parts": {"text": "x"}}}]}),
        json!({"candidates": [{"content": {"parts": [null, 1, "x", {"functionCall": 3}]}}]}),
        json!({"usageMetadata": "many", "promptFeedback": 1, "modelVersion": 5}),
    ] {
        let answer = ask(&Service::whole(hostile.clone()), ChatOptions::default()).unwrap();
        assert!(answer.text().is_empty(), "{hostile}");
        let stream = client_of(&Service::stream([hostile]));
        let (_, end) = updates(&stream, hello(ChatOptions::default()));
        assert_eq!(end.unwrap().text().len(), 0);
    }
    let no_json = Service::new([Answer::Body(StatusCode::OK, "<html>".into())]);
    let error = ask(&no_json, ChatOptions::default()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidResponse);
}

#[test]
fn a_long_stream_takes_linear_time() {
    let start = Instant::now();
    let count = 20_000;
    let events = (0..count).map(|_| middle(json!([{"text": "word "}])));
    let events = events.chain([answer(json!([{"text": "end"}]))]);
    let client = client_of(&Service::stream(events));
    let end = send(&client, hello(ChatOptions::default())).unwrap();
    assert_eq!(end.text().len(), count * 5 + 3);
    assert!(start.elapsed() < Duration::from_secs(15));
}

/// The service is silent. A stop of the program ends the wait.
#[test]
fn a_stop_ends_the_wait_for_the_service() {
    use agent_framework_transport::{
        BoxFuture, Transport, TransportError, TransportRequest, TransportResponse,
    };
    struct Silent;
    impl Transport for Silent {
        fn send(
            &self,
            _: TransportRequest,
        ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
            Box::pin(std::future::pending())
        }
    }
    let client = crate::service::builder().model("m").transport(Silent);
    let client = client.build().unwrap();
    let stop = StopToken::new();
    let mut request = hello(ChatOptions::default());
    request.call.stop = stop.clone();
    run(async {
        let answer = client.respond(request).finish();
        let stopper = async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            stop.stop("enough");
        };
        let (answer, ()) = tokio::join!(answer, stopper);
        answer.unwrap_err();
    });
}

/// A service that gives the same token again and again would keep the client busy without an end.
#[test]
fn a_token_that_leads_nowhere_ends_the_answer() {
    let same = || piece("x", Some("a"), Some("CONTINUATION"));
    let whole = Service::new([body(same()), body(same()), body(same())]);
    let error = ask(&whole, ChatOptions::default()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidResponse);
    assert_eq!(whole.requests().len(), 2);

    let events = || Answer::Events(vec![same()], None);
    let stream = Service::new([events(), events(), events()]);
    let error = send(&client_of(&stream), hello(ChatOptions::default())).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidResponse);
    assert_eq!(stream.requests().len(), 2);

    let breaking = || broken(vec![same()]);
    let service = Service::new((0..10).map(|_| breaking()));
    send(&client_of(&service), hello(ChatOptions::default())).unwrap_err();
    assert_eq!(service.requests().len(), 4);
}

/// Two tokens in turn lead nowhere too.
#[test]
fn tokens_in_a_circle_end_the_answer() {
    let pieces = || {
        let tokens = ["a", "b"].into_iter().cycle().take(8);
        tokens.map(|token| piece("x", Some(token), Some("CONTINUATION")))
    };
    let whole = Service::new(pieces().map(body));
    let error = ask(&whole, ChatOptions::default()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidResponse);
    assert_eq!(whole.requests().len(), 3);

    let stream = Service::new(pieces().map(|piece| Answer::Events(vec![piece], None)));
    let error = send(&client_of(&stream), hello(ChatOptions::default())).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidResponse);
    assert_eq!(stream.requests().len(), 3);

    // Also when each body breaks after its token.
    let service = Service::new(pieces().map(|piece| broken(vec![piece])));
    send(&client_of(&service), hello(ChatOptions::default())).unwrap_err();
    assert_eq!(service.requests().len(), 3);
}

/// A service can also have a new token each time.
#[test]
fn an_answer_has_a_limit_of_pieces() {
    let pieces = || (0..1_100).map(|number| piece("x", Some(&number.to_string()), None));
    let whole = Service::new(pieces().map(body));
    let error = ask(&whole, ChatOptions::default()).unwrap_err();
    assert!(error.message().contains("too many pieces"), "{error}");
    assert_eq!(whole.requests().len(), 1_001);

    let stream = Service::new(pieces().map(|piece| Answer::Events(vec![piece], None)));
    let error = send(&client_of(&stream), hello(ChatOptions::default())).unwrap_err();
    assert!(error.message().contains("too many pieces"), "{error}");
    assert_eq!(stream.requests().len(), 1_001);
}

/// The page of a gateway is no answer, also with the status of a success.
#[test]
fn a_stream_without_an_event_is_an_error() {
    let service = Service::new([Answer::Events(Vec::new(), None)]);
    let error = send(&client_of(&service), hello(ChatOptions::default())).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidResponse);
}

#[test]
fn eof_before_finish_cannot_confirm_a_tool_call() {
    let call = middle(json!([{"functionCall":{"name":"send","args":{"n":1}}}]));
    let service = Service::new([Answer::Events(vec![call], None)]);
    let (_, end) = updates(&client_of(&service), hello(ChatOptions::default()));
    assert!(end.is_err(), "{end:?}");
}

/// Gemini says `STOP` also for a call. Each other reason says that the answer is not what the model wanted to say.
#[test]
fn only_a_reason_that_fits_confirms_a_call() {
    let ended = |reason: &str| {
        let mut answer = middle(json!([{"functionCall": {"name": "send", "args": {"n": 1}}}]));
        answer["candidates"][0]["finishReason"] = reason.into();
        answer
    };
    let clients = |reason: &str| {
        let stream = client_of(&Service::stream([ended(reason)]));
        let whole_body = client_of(&Service::new([body(ended(reason))]));
        [
            stream.respond(hello(ChatOptions::default())),
            whole_body.respond(whole(ChatOptions::default())),
        ]
    };
    for reason in [
        "MAX_TOKENS",
        "SAFETY",
        "MALFORMED_FUNCTION_CALL",
        "UNEXPECTED_TOOL_CALL",
        "TOO_MANY_TOOL_CALLS",
    ] {
        for answer in clients(reason) {
            run(check_no_local_call(answer)).unwrap_err();
        }
    }
    for answer in clients("STOP") {
        let answer = run(answer.finish()).unwrap();
        assert!(answer.messages[0].contents.iter().any(is_local_call));
    }
}

/// The service can send the counts in an event of their own, after the reason for the end.
#[test]
fn counts_after_the_end_reach_the_reader() {
    let usage = json!({"promptTokenCount": 3, "candidatesTokenCount": 4, "totalTokenCount": 7});
    let events = [
        middle(json!([{"text": "Hello "}])),
        with(
            answer(json!([{"text": "world!"}])),
            "usageMetadata",
            Value::Null,
        ),
        json!({"usageMetadata": usage}),
    ];
    let (updates, answer) = stream_of(events);
    let shown = updates.iter().flat_map(|update| &update.contents);
    let shown = shown.filter(|content| content.type_name() == "usage");
    assert_eq!(shown.count(), 1);
    let usage = answer.usage_details.unwrap();
    assert_eq!(usage.get(UsageDetails::TOTAL), Some(7));
}
