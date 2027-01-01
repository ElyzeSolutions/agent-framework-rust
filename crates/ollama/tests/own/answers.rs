//! Streams that are cut anywhere, that break, or that say something strange.

use std::time::{Duration, Instant};

use agent_framework_core::embedding::{EmbeddingClient, EmbeddingOptions, IntoInputs as _};
use agent_framework_core::types::{ErrorKind, FinishReason};
use agent_framework_core::{ChatClient, ChatOptions, Delivery, Environment, StopToken};
use agent_framework_engine::{LoopConfig, LoopRequest, ToolLoop};
use agent_framework_ollama::{OllamaAnswer, OllamaEmbeddingClient, ServiceError};
use agent_framework_testkit::check_no_local_call;
use agent_framework_transport::{
    BoxFuture, Transport, TransportError, TransportErrorKind, TransportRequest, TransportResponse,
};
use http::StatusCode;
use serde_json::{Value, json};

use crate::service::{
    Answer, Server, answer, ask, builder, call, client_of, hello, hello_world, run, send,
    stream_answer, stream_of, updates, with_tools,
};

fn line(text: &str) -> Value {
    answer(json!({"content": text}), json!({"done": false}))
}

fn last(text: &str) -> Value {
    answer(
        json!({"content": text}),
        json!({"done": true, "done_reason": "stop", "load_duration": 7}),
    )
}

#[test]
fn a_stream_can_be_cut_anywhere() {
    let text = format!("{}\r\n\n{}", line("Grüße "), last("Ende"));
    for size in [1, 2, 7, 1000] {
        let letters: Vec<_> = text.chars().collect();
        let parts = letters.chunks(size).map(|part| part.iter().collect());
        let server = Server::new([Answer::Parts(parts.collect(), None)]);
        let end = send(&client_of(&server), hello(ChatOptions::default())).unwrap();
        assert_eq!(end.text(), "Grüße Ende");
        assert_eq!(end.finish_reason, Some(FinishReason::STOP));
    }
}

#[test]
fn the_answer_of_ollama_stays_in_the_update() {
    let (updates, _) = stream_of([last("x")]);
    let raw = updates[0].raw.get::<OllamaAnswer>().unwrap();
    assert_eq!(raw.0["load_duration"], 7);
    // The words of a conversation do not belong into a log.
    assert_eq!(format!("{raw:?}"), "OllamaAnswer(..)");
}

fn broken(lines: Vec<Value>) -> Server {
    let lines = lines.into_iter().map(|line| format!("{line}\n")).collect();
    Server::new([Answer::Parts(lines, Some(TransportErrorKind::Interrupted))])
}

#[test]
fn a_broken_stream_is_an_error_before_its_end_and_nothing_after_it() {
    let client = client_of(&broken(vec![line("one")]));
    let (seen, end) = updates(&client, hello(ChatOptions::default()));
    assert_eq!(seen.len(), 1);
    assert_eq!(end.unwrap_err().kind(), ErrorKind::ChatClient);

    let complete = client_of(&broken(vec![line("one "), last("two")]));
    assert_eq!(
        send(&complete, hello(ChatOptions::default()))
            .unwrap()
            .text(),
        "one two"
    );
}

#[test]
fn an_error_of_the_server_keeps_its_text_and_its_status() {
    let text = json!({"error": "model 'x' not found"}).to_string();
    let server = Server::new([Answer::Body(StatusCode::NOT_FOUND, text)]);
    let error = ask(&server, ChatOptions::default()).unwrap_err();
    assert!(error.message().contains("model 'x' not found"));
    let cause = std::error::Error::source(&error).unwrap();
    let cause = cause.downcast_ref::<ServiceError>().unwrap();
    assert_eq!(cause.status, Some(StatusCode::NOT_FOUND));

    let client = client_of(&Server::stream([
        line("one"),
        json!({"error": "out of memory"}),
    ]));
    let (seen, end) = updates(&client, hello(ChatOptions::default()));
    assert_eq!(seen.len(), 1);
    assert!(end.unwrap_err().message().contains("out of memory"));
}

#[test]
fn hostile_answers_end_with_an_error_or_with_nothing() {
    for hostile in [
        json!([]),
        json!("text"),
        json!({"message": "text"}),
        json!({"message": {"content": 5, "thinking": [], "tool_calls": {"function": 1}}}),
        json!({"message": {"tool_calls": [null, 1, {"function": "x"}]}, "done": "yes"}),
        json!({"model": 1, "created_at": {}, "eval_count": "many", "done_reason": 4, "done": true}),
    ] {
        let answer = ask(&Server::whole(hostile.clone()), ChatOptions::default()).unwrap();
        assert_eq!(answer.messages[0].contents.len(), 0, "{hostile}");
        assert_eq!(answer.finish_reason, None);
        assert_eq!(stream_of([hostile]).1.text(), "");
    }
    let page = || Answer::Parts(vec!["<html>".into()], None);
    let error = ask(&Server::new([page()]), ChatOptions::default()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidResponse);
    let error = send(
        &client_of(&Server::new([page()])),
        hello(ChatOptions::default()),
    );
    assert_eq!(
        error.unwrap_err().kind(),
        ErrorKind::ChatClientInvalidResponse
    );
}

#[test]
fn a_long_stream_takes_linear_time() {
    let start = Instant::now();
    let lines = (0..20_000).map(|_| line("word ")).chain([last("end")]);
    assert_eq!(stream_of(lines).1.text().len(), 100_003);
    assert!(start.elapsed() < Duration::from_secs(15));
}

/// The model still loads. A stop of the program ends the wait.
#[test]
fn a_stop_ends_the_wait_for_the_server() {
    struct Silent;
    impl Transport for Silent {
        fn send(
            &self,
            _: TransportRequest,
        ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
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

#[test]
fn a_wrong_answer_with_vectors_is_an_error() {
    let embed = |server: Server, input: agent_framework_core::types::Content| {
        let client = OllamaEmbeddingClient::builder().environment(Environment::empty());
        let client = client.model("m").transport(server).build().unwrap();
        run(client.embed(&input.into_inputs(), &EmbeddingOptions::new())).unwrap_err()
    };
    for answer in [
        json!({"embeddings": []}),
        json!({"embeddings": [[1.0], [2.0]]}),
        json!({"embeddings": [[]]}),
        json!({"embeddings": [["x"]]}),
        json!([]),
    ] {
        let error = embed(Server::whole(answer), "text".into());
        assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    }
    let refused = Server::new([Answer::Body(
        StatusCode::BAD_REQUEST,
        r#"{"error": "too long"}"#.into(),
    )]);
    let error = embed(refused, "text".into());
    assert_eq!(error.kind(), ErrorKind::Integration);
    assert!(error.message().contains("too long"));
    let image = agent_framework_core::types::Content::data(b"x", "image/png");
    assert_eq!(
        embed(Server::default(), image).kind(),
        ErrorKind::InvalidValue
    );
}

fn with_call(more: Value) -> Value {
    answer(call(), more)
}

/// Python gives the answer with its reason here, so the answer stays. Its call is only there for information.
#[test]
fn an_answer_that_reached_a_limit_keeps_its_call_and_nobody_runs_it() {
    let end = || json!({"done": true, "done_reason": "length"});
    let streams = [
        vec![
            with_call(json!({"done": false})),
            answer(json!({"content": ""}), end()),
        ],
        vec![with_call(end())],
    ];
    let mut answers: Vec<_> = streams
        .map(|lines| client_of(&Server::stream(lines)).respond(hello(ChatOptions::default())))
        .into();
    let whole = hello(ChatOptions::default()).with_delivery(Delivery::Whole);
    answers.push(client_of(&Server::whole(with_call(end()))).respond(whole));
    for answer in answers {
        let answer = run(check_no_local_call(answer)).unwrap();
        assert_eq!(answer.finish_reason, Some(FinishReason::LENGTH));
        let contents = answer.messages[0].contents.iter();
        let calls: Vec<_> = contents.filter_map(|it| it.as_function_call()).collect();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].arguments_map()["arg1"], "value1");
    }
}

/// The loop joins the updates itself, so it must see the last word too.
#[test]
fn the_tool_loop_does_not_run_a_call_after_a_limit() {
    let lines = [
        with_call(json!({"done": false})),
        answer(
            json!({"content": ""}),
            json!({"done": true, "done_reason": "length"}),
        ),
    ];
    let server = Server::new([stream_answer(lines)]);
    let tool_loop = ToolLoop::new(client_of(&server), LoopConfig::default()).unwrap();
    let request = LoopRequest::new(
        vec![agent_framework_core::types::Message::user("hello world")],
        with_tools(vec![hello_world()]),
    );
    let answer = run(tool_loop.run(request).finish()).unwrap();
    assert_eq!(answer.response.finish_reason, Some(FinishReason::LENGTH));
    let messages = answer.response.messages.iter();
    let mut contents = messages.flat_map(|message| &message.contents);
    assert!(!contents.any(|it| it.as_function_result().is_some()));
    // One answer was prepared, so a second request would panic.
    assert_eq!(server.bodies().len(), 1);
}

#[test]
fn a_stream_without_its_last_line_does_not_confirm_a_call() {
    let server = Server::stream([with_call(json!({"done": false}))]);
    let answer = client_of(&server).respond(hello(ChatOptions::default()));
    let error = run(check_no_local_call(answer)).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ResponseInvalidated);
}

/// Both lines can come in one part of the body.
#[test]
fn nothing_after_the_last_line_counts() {
    let text = format!("{}\n{}\n{}\n", line("one "), last("two"), line(" three"));
    let server = Server::new([Answer::Parts(vec![text], None)]);
    let (seen, end) = updates(&client_of(&server), hello(ChatOptions::default()));
    assert_eq!(seen.len(), 2);
    assert_eq!(end.unwrap().text(), "one two");
}
