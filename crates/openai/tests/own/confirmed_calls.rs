//! A call runs only after the service confirmed the end of the answer, in both APIs, in a stream and in a whole answer.

use agent_framework_core::types::{ChatResponse, ErrorKind, FinishReason, Result};
use agent_framework_core::{ChatClient as _, ChatOptions, ChatStream, is_local_call};
use agent_framework_openai::response::{AnswerFacts, Interrupted, read_events};
use agent_framework_testkit::check_no_local_call;
use agent_framework_transport::Body;
use http::StatusCode;
use serde_json::{Value, json};

use crate::answers::{answer, body, context, run, set};
use crate::completions::{chunk, client_of, completion, events};
use crate::requests::{Service, hello, whole};

fn has_local_call(answer: &ChatResponse) -> bool {
    let mut contents = answer.messages.iter().flat_map(|it| &it.contents);
    contents.any(is_local_call)
}

// Chat Completions.

fn tool_call() -> Value {
    json!({"index": 0, "id": "c1", "type": "function", "function": {"name": "send", "arguments": "{}"}})
}

/// The answer of a service that sends these choices as events. `mark`: the last event is `[DONE]`.
fn streamed(chunks: &[Value], mark: bool) -> ChatStream {
    let mut text = events(chunks);
    if !mark {
        text = text.replace("data: [DONE]\n\n", "");
    }
    let service = Service::with_text(StatusCode::OK, text);
    client_of(&service).respond(hello(ChatOptions::default()))
}

fn in_one_body(choices: Value) -> ChatStream {
    let mut answer = completion(json!({}));
    answer["choices"] = choices;
    let service = Service::with(StatusCode::OK, &answer);
    client_of(&service).respond(whole(hello(ChatOptions::default())))
}

fn piece(index: u32, delta: Value, reason: Option<&str>) -> Value {
    json!({"index": index, "delta": delta, "finish_reason": reason})
}

fn both(reason: &str) -> [ChatStream; 2] {
    let call = json!({"tool_calls": [tool_call()]});
    let chunks = [
        piece(0, call.clone(), None),
        piece(0, json!({}), Some(reason)),
    ];
    let chunks = chunks.map(|choice| chunk(json!({"choices": [choice]})));
    let choice = json!({"index": 0, "message": call, "finish_reason": reason});
    [streamed(&chunks, true), in_one_body(json!([choice]))]
}

#[test]
fn completions_need_a_reason_that_fits_a_call() {
    for reason in ["length", "content_filter", "something_new"] {
        for answer in both(reason) {
            let error = run(check_no_local_call(answer)).unwrap_err();
            assert_eq!(error.detail(), Some(&FinishReason::from(reason)));
        }
    }
    for reason in ["tool_calls", "stop", "function_call"] {
        for answer in both(reason) {
            assert!(has_local_call(&run(answer.finish()).unwrap()));
        }
    }
}

/// The good end of one choice says nothing about another one.
#[test]
fn each_choice_of_a_completion_has_its_own_end() {
    let call = json!({"tool_calls": [tool_call()]});
    let text = json!({"content": "a"});
    for first in [Some("length"), None] {
        let chunks = [
            json!([piece(0, call.clone(), None), piece(1, text.clone(), None)]),
            json!([
                piece(0, json!({}), first),
                piece(1, json!({}), Some("stop"))
            ]),
        ];
        let chunks = chunks.map(|choices| chunk(json!({"choices": choices})));
        let answer = streamed(&chunks, false);
        if first.is_some() {
            run(check_no_local_call(answer)).unwrap_err();
        } else {
            // The body ended too early for this choice.
            let error = run(answer.finish()).unwrap_err();
            assert!(error.detail::<Interrupted>().is_some(), "{error}");
        }
    }
    let choices = json!([
        {"index": 0, "message": call, "finish_reason": "length"},
        {"index": 1, "message": text, "finish_reason": "stop"},
    ]);
    run(check_no_local_call(in_one_body(choices))).unwrap_err();
}

// Responses.

fn output() -> Value {
    json!([
        {"type": "function_call", "id": "fc_1", "call_id": "c1", "name": "send", "arguments": "{}"},
    ])
}

fn ended(status: &str, reason: Option<&str>, output: Value) -> Value {
    let mut answer = answer(output);
    let details = reason.map(|reason| json!({"reason": reason}));
    set(
        &mut answer,
        json!({"status": status, "incomplete_details": details}),
    );
    answer
}

fn read_whole(answer: &Value) -> Result<ChatResponse> {
    crate::answers::read(answer, &context())
}

/// The events of an answer with this end. The calls come before it.
fn read_end(answer: &Value, event: &str) -> ChatStream {
    let items = answer["output"].as_array().unwrap().iter().enumerate();
    let mut all: Vec<_> = items
        .map(|(index, item)| {
            json!({"type": "response.output_item.done", "output_index": index, "item": item})
        })
        .collect();
    all.push(json!({"type": format!("response.{event}"), "response": answer}));
    read_events(Body::full(body(&all)), context())
}

const NOT_CONFIRMED: [(&str, Option<&str>); 5] = [
    ("incomplete", Some("max_output_tokens")),
    ("incomplete", Some("content_filter")),
    ("incomplete", Some("max_tool_calls")),
    ("failed", None),
    ("cancelled", None),
];

#[test]
fn a_response_must_be_completed_before_its_calls_run() {
    let screen = json!([
        {"type": "computer_call", "id": "cu_1", "call_id": "c1", "status": "completed",
         "actions": [{"type": "screenshot"}], "pending_safety_checks": []},
    ]);
    for output in [output(), screen] {
        for (status, reason) in NOT_CONFIRMED {
            let answer = ended(status, reason, output.clone());
            run(check_no_local_call(read_end(&answer, status))).unwrap_err();
            let error = read_whole(&answer).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::ResponseInvalidated, "{status}");
        }
        let answer = ended("completed", None, output);
        assert!(has_local_call(&read_whole(&answer).unwrap()));
        let streamed = run(read_end(&answer, "completed").finish()).unwrap();
        assert!(has_local_call(&streamed));
    }
}

/// Some services leave the state out. The name of the event says it too.
#[test]
fn the_name_of_the_last_event_is_a_state() {
    let mut answer = answer(output());
    answer.as_object_mut().unwrap().remove("status");
    assert!(has_local_call(&read_whole(&answer).unwrap()));
    let streamed = run(read_end(&answer, "completed").finish()).unwrap();
    assert!(has_local_call(&streamed));
    for event in ["incomplete", "failed", "cancelled"] {
        run(check_no_local_call(read_end(&answer, event))).unwrap_err();
    }
}

/// An answer in the background can show a call while the work goes on. The complete answer brings it again.
#[test]
fn a_call_of_a_running_response_waits_for_its_end() {
    let answer = read_whole(&ended("in_progress", None, output())).unwrap();
    assert!(answer.continuation_token.is_some());
    assert!(!has_local_call(&answer));
    let call = answer.messages[0].contents[0].as_function_call().unwrap();
    assert_eq!((&*call.name, &*call.call_id), ("send", "c1"));
}

/// Without a call, an answer that ended early is still a result.
#[test]
fn a_text_that_was_cut_stays_an_answer() {
    let text =
        json!([{"type": "message", "id": "m", "content": [{"type": "output_text", "text": "a"}]}]);
    let answer = read_whole(&ended("incomplete", Some("max_output_tokens"), text)).unwrap();
    assert_eq!(answer.finish_reason, Some(FinishReason::LENGTH));
    assert_eq!(answer.text(), "a");
    let facts = AnswerFacts::of(&answer.raw).unwrap();
    assert_eq!(facts.status.as_deref(), Some("incomplete"));
}
