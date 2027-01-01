//! Streams that are cut anywhere, that break, or that say something strange.

use std::time::{Duration, Instant};

use agent_framework_core::embedding::{
    EmbeddingClient, EmbeddingOptions, Embeddings, IntoInputs as _,
};
use agent_framework_core::types::{Content, ErrorKind, FinishReason, Result};
use agent_framework_core::{
    ChatClient, ChatOptions, Delivery, Environment, StopToken, is_local_call,
};
use agent_framework_mistral::{MistralAnswer, MistralEmbeddingClient, ServiceError};
use agent_framework_testkit::check_no_local_call;
use agent_framework_transport::{
    BoxFuture, Transport, TransportError, TransportErrorKind, TransportRequest, TransportResponse,
};
use http::StatusCode;
use serde_json::{Value, json};

use crate::service::{
    Answer, Server, ask, builder, client_of, event, hello, run, say, send, stream_of, updates, with,
};

fn part(text: &str) -> Value {
    event(json!({"content": text}), None)
}

fn last(text: &str) -> Value {
    event(json!({"content": text}), Some("stop"))
}

#[test]
fn a_stream_can_be_cut_anywhere() {
    let text = format!(
        ": hi\r\n\r\ndata: {}\r\n\r\ndata: {}\n\n",
        part("Grüße "),
        last("Ende")
    );
    for size in [1, 2, 7, 1000] {
        let letters: Vec<_> = text.chars().collect();
        let parts = letters.chunks(size).map(|part| part.iter().collect());
        let server = Server::new([Answer::Parts(parts.collect(), None)]);
        let end = send(&client_of(&server), hello(ChatOptions::default())).unwrap();
        assert_eq!(end.text(), "Grüße Ende");
        assert_eq!(end.finish_reason, Some(FinishReason::STOP));
        assert_eq!(
            end.created_at.as_deref(),
            Some("2024-07-29T10:40:00.000000Z")
        );
    }
}

#[test]
fn the_answer_of_mistral_stays_in_the_update() {
    let (updates, _) = stream_of([last("x")]);
    let raw = updates[0].raw.get::<MistralAnswer>().unwrap();
    assert_eq!(raw.0["id"], "chunk-id");
    // The words of a conversation do not belong into a log.
    assert_eq!(format!("{raw:?}"), "MistralAnswer(..)");
}

/// With the option `n` each event can belong to another answer.
#[test]
fn a_second_answer_does_not_mix_into_the_first_one() {
    let mut other = last("other");
    other["choices"][0]["index"] = 1.into();
    let (_, answer) = stream_of([part("one "), other, part("two")]);
    assert_eq!(answer.text(), "one two");
    assert_eq!(answer.finish_reason, None);
}

fn broken(events: &[Value], end: &str) -> Server {
    let events = events.iter().map(|event| format!("data: {event}\n\n"));
    let parts = events.chain([end.to_owned()]).collect();
    Server::new([Answer::Parts(parts, Some(TransportErrorKind::Interrupted))])
}

#[test]
fn a_broken_stream_is_an_error_before_its_end_and_nothing_after_it() {
    let client = client_of(&broken(&[part("one")], ""));
    let (seen, end) = updates(&client, hello(ChatOptions::default()));
    assert_eq!(seen.len(), 1);
    assert_eq!(end.unwrap_err().kind(), ErrorKind::ChatClient);

    let complete = client_of(&broken(&[last("one")], "data: [DONE]\n\n"));
    assert_eq!(
        send(&complete, hello(ChatOptions::default()))
            .unwrap()
            .text(),
        "one"
    );
}

#[test]
fn an_answer_in_one_body_is_read_as_a_stream() {
    let client = client_of(&Server::whole(say("whole")));
    let (seen, end) = updates(&client, hello(ChatOptions::default()));
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].text(), "whole");
    assert_eq!(end.unwrap().text(), "whole");
}

#[test]
fn a_page_in_the_place_of_a_stream_is_an_error() {
    let server = Server::new([Answer::Parts(vec!["<html>\n</html>\n".into()], None)]);
    let error = send(&client_of(&server), hello(ChatOptions::default())).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidResponse);
}

fn refused(status: StatusCode, body: Value) -> agent_framework_core::types::Error {
    let server = Server::new([Answer::Body(status, body.to_string())]);
    ask(&server, ChatOptions::default()).unwrap_err()
}

#[test]
fn an_error_names_the_wrong_field_and_not_its_value() {
    let wrong = json!({"type": "missing", "loc": ["body", "messages", 0], "msg": "Field required", "input": "private"});
    for body in [
        json!({"detail": [wrong]}),
        json!({"object": "error", "message": {"detail": [wrong]}, "code": "3051"}),
    ] {
        let error = refused(StatusCode::UNPROCESSABLE_ENTITY, body);
        assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
        assert!(error.message().contains("status 422"));
        assert!(error.message().contains("Field required (body.messages.0)"));
        assert!(!format!("{error} {error:?}").contains("private"));
        let cause = std::error::Error::source(&error).unwrap();
        let cause = cause.downcast_ref::<ServiceError>().unwrap();
        assert_eq!(cause.status, Some(StatusCode::UNPROCESSABLE_ENTITY));
        assert!(!cause.body.is_empty());
    }
}

#[test]
fn an_error_inside_of_a_stream_ends_it() {
    for error in [
        json!({"object": "error", "message": "out of capacity", "code": 3505}),
        json!({"error": {"message": "out of capacity"}}),
        json!({"error": "out of capacity"}),
    ] {
        let client = client_of(&Server::stream([part("one"), error]));
        let (seen, end) = updates(&client, hello(ChatOptions::default()));
        assert_eq!(seen.len(), 1);
        assert!(end.unwrap_err().message().contains("out of capacity"));
    }
}

#[test]
fn hostile_answers_end_with_an_error_or_with_nothing() {
    for hostile in [
        json!({}),
        json!({"choices": [{"message": "text", "delta": "text"}]}),
        json!({"choices": [{"message": {"content": 5, "tool_calls": {"a": 1}}, "finish_reason": 4}]}),
        json!({"choices": [{"message": {"content": [null, 1, {"type": "thinking", "thinking": 1}]}}]}),
        json!({"id": 1, "model": [], "created": 1e300, "usage": "many", "choices": null}),
    ] {
        let answer = ask(&Server::whole(hostile.clone()), ChatOptions::default()).unwrap();
        assert_eq!(answer.messages[0].contents.len(), 0, "{hostile}");
        assert_eq!((answer.finish_reason, answer.created_at), (None, None));
        assert_eq!(stream_of([hostile]).1.text(), "");
    }
}

#[test]
fn a_long_stream_takes_linear_time() {
    let start = Instant::now();
    let events = (0..20_000).map(|_| part("word ")).chain([last("end")]);
    assert_eq!(stream_of(events).1.text().len(), 100_003);
    assert!(start.elapsed() < Duration::from_secs(15));
}

/// A stop of the program ends the wait for the service.
#[test]
fn a_stop_ends_the_wait_for_the_service() {
    struct Silent;
    impl Transport for Silent {
        fn send(
            &self,
            _: TransportRequest,
        ) -> BoxFuture<'_, std::result::Result<TransportResponse, TransportError>> {
            Box::pin(std::future::pending())
        }
    }
    let client = builder().transport(Silent).build().unwrap();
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

fn embed(answer: Value, inputs: Vec<Content>) -> Result<Embeddings> {
    let client = MistralEmbeddingClient::builder().environment(Environment::empty());
    let client = client
        .model("m")
        .transport(Server::whole(answer))
        .build()
        .unwrap();
    run(client.embed(&inputs.into_inputs(), &EmbeddingOptions::new()))
}

#[test]
fn vectors_come_in_the_order_of_the_inputs() {
    let item = |index: u32, number: f32| json!({"index": index, "embedding": [number]});
    let answer = json!({"data": [item(2, 2.0), item(0, 0.0), item(1, 1.0)]});
    let inputs = ["a", "b", "c"].map(Content::text).to_vec();
    let found = embed(answer, inputs).unwrap();
    let numbers = found.items.iter().map(|item| item.vector.to_f32().unwrap());
    assert_eq!(numbers.collect::<Vec<_>>(), [[0.0], [1.0], [2.0]]);
}

#[test]
fn a_wrong_answer_with_vectors_is_an_error() {
    for answer in [
        json!({"data": []}),
        json!({"data": [{"embedding": [1.0]}, {"embedding": [2.0]}]}),
        json!({"data": [{"embedding": []}]}),
        json!({"data": [{"embedding": ["x"]}]}),
    ] {
        let error = embed(answer, vec![Content::text("text")]).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    }
    let image = Content::data(b"x", "image/png");
    let error = embed(with(say(""), "data", json!([])), vec![image]).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
}

#[test]
fn eof_does_not_publish_an_unconfirmed_call() {
    let call = crate::service::call("send", json!("{}"), Some("aaaaaaaa1"), Some(0));
    let delta = event(json!({"tool_calls":[call]}), None);
    let server = Server::new([Answer::Parts(vec![format!("data: {delta}\n\n")], None)]);
    let (_, end) = updates(&client_of(&server), hello(ChatOptions::default()));
    assert!(end.is_err(), "{end:?}");
}

#[test]
fn only_a_reason_that_fits_confirms_a_call() {
    let call = || {
        json!([crate::service::call(
            "send",
            json!("{}"),
            Some("aaaaaaaa1"),
            Some(0)
        )])
    };
    let whole = |reason: &str| {
        let answer = crate::service::answer(json!({"tool_calls": call()}), reason);
        let request = hello(ChatOptions::default()).with_delivery(Delivery::Whole);
        client_of(&Server::whole(answer)).respond(request)
    };
    let stream = |reason: &str| {
        let events = [
            event(json!({"tool_calls": call()}), None),
            event(json!({"content": ""}), Some(reason)),
        ];
        client_of(&Server::stream(events)).respond(hello(ChatOptions::default()))
    };
    for reason in ["length", "model_length", "error", "content_filter"] {
        for answer in [whole(reason), stream(reason)] {
            run(check_no_local_call(answer)).unwrap_err();
        }
    }
    for reason in ["tool_calls", "stop"] {
        for answer in [whole(reason), stream(reason)] {
            let answer = run(answer.finish()).unwrap();
            assert!(answer.messages[0].contents.iter().any(is_local_call));
        }
    }
}

/// The updates before the error do not have the call either. Python requires the call when the stream has its last mark.
#[test]
fn a_cut_stream_never_shows_its_open_call() {
    let call = crate::service::call("send", json!("{}"), Some("aaaaaaaa1"), Some(0));
    let part = event(json!({"tool_calls": [call]}), None);
    let server = Server::new([Answer::Parts(vec![format!("data: {part}\n\n")], None)]);
    let (seen, end) = updates(&client_of(&server), hello(ChatOptions::default()));
    assert_eq!(end.unwrap_err().kind(), ErrorKind::ResponseInvalidated);
    let mut contents = seen.iter().flat_map(|update| &update.contents);
    assert!(!contents.any(is_local_call));

    let (_, end) = stream_of([part]);
    assert!(end.messages[0].contents.iter().any(is_local_call));
}

/// The order of vectors without numbers is the order of the texts. With numbers, each text has one.
#[test]
fn vectors_with_missing_numbers_are_no_answer() {
    let vectors = |indexes: [Value; 2]| {
        let [first, second] = indexes;
        let data = json!([
            {"index": first, "embedding": [1.0]}, {"index": second, "embedding": [2.0]},
        ]);
        let server = Server::whole(json!({"data": data}));
        let builder = MistralEmbeddingClient::builder().environment(Environment::empty());
        let client = builder.model("m").transport(server).build().unwrap();
        run(client.embed(&["a", "b"].into_inputs(), &EmbeddingOptions::new()))
    };
    let numbers = |indexes| {
        let vectors: Embeddings = vectors(indexes).unwrap();
        vectors
            .items
            .iter()
            .map(|it| it.vector.to_f32().unwrap()[0])
            .collect::<Vec<_>>()
    };
    assert_eq!(numbers([json!(1), json!(0)]), [2.0, 1.0]);
    assert_eq!(numbers([json!(null), json!(null)]), [1.0, 2.0]);
    for wrong in [
        [json!(null), json!(0)],
        [json!(1), json!(1)],
        [json!(0), json!(2)],
    ] {
        let error = vectors(wrong.clone()).unwrap_err();
        assert_eq!(
            error.kind(),
            ErrorKind::IntegrationInvalidResponse,
            "{wrong:?}"
        );
    }
}

/// The answers of one request can come in any order.
#[test]
fn the_first_answer_is_the_one_with_the_first_number() {
    let choice = |index: u32, text: &str| {
        let message = json!({"role": "assistant", "content": text});
        json!({"index": index, "finish_reason": "stop", "message": message, "delta": message})
    };
    let choices = json!([choice(1, "second"), choice(0, "first")]);
    let whole = ask(
        &Server::whole(with(say("x"), "choices", choices.clone())),
        ChatOptions::default(),
    );
    assert_eq!(whole.unwrap().text(), "first");
    let (_, streamed) = stream_of([with(last("x"), "choices", choices)]);
    assert_eq!(streamed.text(), "first");
}
