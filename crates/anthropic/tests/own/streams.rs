//! Streams: how they are cut, how they end, and what the client does with odd ones.

use std::time::Duration;

use agent_framework_anthropic::response::{AnswerContext, Interrupted, read_events};
use agent_framework_core::types::{ContentKind, ErrorKind, FinishReason, MergeMode, TextState};
use agent_framework_core::{ChatClient as _, ChatOptions, StopToken};
use agent_framework_testkit::{check_no_local_call, tool};
use agent_framework_transport::Body;
use bytes::Bytes;
use futures_util::StreamExt as _;
use serde_json::{Value, json};

use crate::answers::{
    Read, around, call_block, close_block, collect, delta, delta_of_message, full_block,
    input_delta, open_block, read_stream, start, stream, stream_blocks, text_events,
};
use crate::live::{LiveService, next};
use crate::requests::{
    Service, builder, client_of, events_text, hello, message, one, run, send, streamed, whole,
    with_tools,
};

fn said(text: &str) -> Value {
    delta(0, json!({"type": "text_delta", "text": text}))
}

fn read_parts(parts: Vec<Bytes>) -> Read {
    let parts = futures_util::stream::iter(parts.into_iter().map(Ok));
    run(async { collect(read_events(Body::stream(parts), AnswerContext::default())).await })
}

/// The network cuts anywhere: inside of a letter, or between the two bytes of a line end. A part can also be empty.
#[test]
fn a_stream_is_the_same_for_each_cut() {
    let blocks = [
        open_block(0, json!({"type": "text", "text": ""})),
        said("Grüezi\n"),
        said("🦀"),
        close_block(0),
    ];
    let body = events_text(&around(&blocks, "end_turn"));
    for body in [body.replace('\n', "\r\n"), body.replace('\n', "\r"), body] {
        for size in [1, 2, 3, 50] {
            let parts = body.as_bytes().chunks(size);
            let parts = parts.flat_map(|part| [Bytes::copy_from_slice(part), Bytes::new()]);
            let read = read_parts(parts.collect());
            assert_eq!(read.answer().text(), "Grüezi\n🦀", "{size}");
        }
    }
}

#[test]
fn a_stream_that_is_cut_is_an_error() {
    let read = stream(&[
        start("msg_1"),
        open_block(0, json!({"type": "text", "text": "Hel"})),
    ]);
    assert_eq!(read.updates.len(), 2);
    assert_eq!(read.error().kind(), ErrorKind::ChatClient);
    let detail = read.error().detail::<Interrupted>().unwrap();
    assert_eq!(detail.response_id.as_deref(), Some("msg_1"));
    assert_eq!(detail.events, 2);
    assert!(read_stream("", AnswerContext::default()).end.is_err());
}

/// Some gateways leave out the last event, or add a mark of another service.
#[test]
fn a_known_reason_is_an_end_too() {
    let mut events = vec![start("msg_1")];
    events.extend(text_events(0, "Hello"));
    events.push(delta_of_message("end_turn"));
    let body = events_text(&events);
    for body in [body.clone(), format!("{body}data: [DONE]\n\n")] {
        let read = read_stream(body, AnswerContext::default());
        assert_eq!(read.answer().text(), "Hello");
        assert_eq!(read.answer().finish_reason, Some(FinishReason::STOP));
    }
}

#[test]
fn an_unknown_block_stays_in_its_place() {
    let mut events = text_events(0, "one").to_vec();
    events.push(open_block(
        1,
        json!({"type": "new_block", "id": "x", "text": "a", "input": {}}),
    ));
    events.push(delta(
        1,
        json!({"type": "new_delta", "text": "b", "more": [1]}),
    ));
    events.push(input_delta(1, r#"{"k":"#));
    events.push(input_delta(1, "1}"));
    events.push(close_block(1));
    events.extend(text_events(2, "two"));
    let read = stream_blocks(&events, "end_turn");
    let contents = read.contents();
    assert_eq!(contents.len(), 3);
    let ContentKind::Other(other) = &contents[1].kind else {
        panic!("{contents:?}")
    };
    assert_eq!(other.type_name, "new_block");
    let written = one(read.answer().messages[0].clone());
    let whole =
        json!({"type": "new_block", "id": "x", "text": "ab", "input": {"k": 1}, "more": [1]});
    assert_eq!(written["content"][1], whole);
}

#[test]
fn each_text_has_its_place() {
    let mut events = vec![
        open_block(0, json!({"type": "thinking", "thinking": "hm"})),
        close_block(0),
    ];
    events.push(open_block(1, json!({"type": "text", "text": ""})));
    events.push(delta(1, json!({"type": "text_delta", "text": "Hi"})));
    events.push(close_block(1));
    let read = stream_blocks(&events, "end_turn");
    let places = read
        .updates
        .iter()
        .filter_map(|update| update.place.as_ref());
    let places: Vec<_> = places
        .map(|place| (place.item_id.as_str(), place.part, place.state))
        .collect();
    let open = ("msg_123", 1, TextState::Open);
    assert_eq!(places, [open, open, ("msg_123", 1, TextState::Done)]);
    assert_eq!(read.contents().len(), 2);
}

/// Python drops the code: the pieces of its input come after the start of the block.
#[test]
fn the_code_of_the_sandbox_comes_when_it_is_complete() {
    let mut events = vec![open_block(
        0,
        call_block("server_tool_use", "srvtoolu_1", "code_execution"),
    )];
    events.push(input_delta(0, r#"{"code":"print("#));
    events.push(input_delta(0, r#"1)"}"#));
    events.push(close_block(0));
    let read = stream_blocks(&events, "end_turn");
    let last = read.parts().pop().unwrap();
    assert_eq!(last.merge_mode, Some(MergeMode::Replace));
    let contents = read.contents();
    let [ContentKind::CodeInterpreterCall(call)] = [&contents[0].kind] else {
        panic!("{contents:?}")
    };
    let inputs = call.inputs.as_ref().unwrap();
    assert_eq!(inputs.len(), 1);
    assert_eq!(inputs[0].as_text(), Some(r#"{"code": "print(1)"}"#));
}

/// A field of an odd type counts as absent. Nothing here may panic, and an answer that ends is an answer.
#[test]
fn odd_events_do_no_harm() {
    let odd = [
        json!(null),
        json!(1),
        json!("x"),
        json!([]),
        json!({}),
        json!({"type": 1}),
        json!({"type": "text", "text": 5}),
    ];
    for value in &odd {
        let mut events = vec![
            value.clone(),
            json!({"type": "content_block_stop", "index": 9}),
        ];
        for kind in [
            "message_start",
            "content_block_start",
            "content_block_delta",
            "message_delta",
            "ping",
            "new",
        ] {
            events.push(json!({
                "type": kind, "index": value, "message": value, "content_block": value, "delta": value, "usage": value,
            }));
        }
        let large = json!({"input_tokens": i64::MAX, "cache_read_input_tokens": i64::MAX, "output_tokens": i64::MIN});
        events.push(json!({"type": "message_delta", "index": i64::MIN, "delta": {"stop_reason": "end_turn"}, "usage": large}));
        events.push(json!({"type": "message_stop"}));
        let read = stream(&events);
        assert!(read.end.is_ok(), "{value}: {:?}", read.error());
    }
    let read = read_stream("data: {\"type\":\n\n", AnswerContext::default());
    assert_eq!(read.error().kind(), ErrorKind::ChatClientInvalidResponse);
}

#[test]
fn two_calls_at_the_same_time_do_not_mix() {
    run(async {
        let (service, [one, two]) = LiveService::new::<2>();
        let client = builder().model("m").transport(service).build().unwrap();
        let mut first = client.respond(hello(<_>::default()));
        let mut second = client.respond(hello(<_>::default()));
        one.push(&[
            start("msg_1"),
            open_block(0, json!({"type": "text", "text": "a"})),
        ]);
        next(&mut first, 2).await;
        two.push(&[
            start("msg_2"),
            open_block(0, json!({"type": "text", "text": "x"})),
        ]);
        next(&mut second, 2).await;
        for (side, text) in [(&two, "y"), (&one, "b")] {
            side.push(&[
                said(text),
                close_block(0),
                delta_of_message("end_turn"),
                json!({"type": "message_stop"}),
            ]);
        }
        let (first, second) = (
            first.finish().await.unwrap(),
            second.finish().await.unwrap(),
        );
        assert_eq!(
            (first.text(), second.text()),
            ("ab".to_owned(), "xy".to_owned())
        );
        assert_eq!(first.response_id.as_deref(), Some("msg_1"));
    });
}

/// Nobody pays for the rest of an answer that nobody reads.
#[test]
fn a_stop_or_a_drop_closes_the_connection() {
    run(async {
        let (service, [one, two]) = LiveService::new::<2>();
        let client = builder().model("m").transport(service).build().unwrap();
        let mut dropped = client.respond(hello(<_>::default()));
        one.push(&[start("msg_1")]);
        next(&mut dropped, 1).await;
        assert!(!one.is_dropped());
        drop(dropped);
        assert!(one.is_dropped());

        let stop = StopToken::new();
        let mut request = hello(<_>::default());
        request.call.stop = stop.clone();
        let mut stopped = client.respond(request);
        two.push(&[start("msg_2")]);
        next(&mut stopped, 1).await;
        let waiting = async {
            tokio::time::sleep(Duration::from_millis(10)).await;
            stop.stop("enough");
        };
        let ((), end) = tokio::join!(waiting, async { stopped.next().await });
        assert!(!matches!(end, Some(Ok(_))));
        drop(stopped);
        assert!(two.is_dropped());
    });
}

/// The final answer is what the updates say together.
#[test]
fn a_block_that_is_complete_at_its_start_appears_once() {
    let block = json!({"type": "redacted_thinking", "data": "abc"});
    let read = stream_blocks(&full_block(0, block.clone()), "end_turn");
    assert_eq!(read.contents().len(), 1);
    assert_eq!(
        one(read.answer().messages[0].clone())["content"],
        json!([block])
    );
}

#[test]
fn local_code_execution_audit_stays_a_function_call() {
    let events = [
        open_block(0, call_block("tool_use", "c1", "audit_code_execution")),
        input_delta(0, r#"{"job":12}"#),
        close_block(0),
    ];
    let read = stream_blocks(&events, "tool_use");
    let content = &read.answer().messages[0].contents[0];
    let call = content.as_function_call().expect("local tool was lost");
    assert_eq!(call.name, "audit_code_execution");
    assert_eq!(call.arguments_map()["job"], 12);
}

/// Python reads this name as the sandbox also in a `tool_use`. A program that has such a tool must still get its call.
#[test]
fn a_tool_of_the_program_with_the_name_of_the_sandbox_gets_its_call() {
    let name = "code_execution_tool";
    let block = call_block("tool_use", "c1", name);
    let kinds = |has_tool: bool| {
        let stream = around(&full_block(0, block.clone()), "tool_use");
        let services = [
            (Service::streams([stream]), false),
            (
                Service::answers([message(json!([block]), "tool_use")]),
                true,
            ),
        ];
        services.map(|(service, is_whole)| {
            let own = tool(name, &[], |_| "done".to_owned());
            let tools = if has_tool { vec![own] } else { Vec::new() };
            let request = hello(with_tools(tools));
            let request = if is_whole {
                whole(request)
            } else {
                streamed(request)
            };
            let answer = send(&client_of(&service), request).unwrap();
            answer.messages[0].contents[0].type_name().to_owned()
        })
    };
    assert_eq!(kinds(true), ["function_call", "function_call"]);
    let sandbox = "code_interpreter_tool_call";
    assert_eq!(kinds(false), [sandbox, sandbox]);
}

/// The rule of all chat clients. Here only `tool_use` confirms a call, as in Python.
#[test]
fn only_tool_use_confirms_a_call() {
    let block = call_block("tool_use", "c1", "send");
    for reason in [
        "max_tokens",
        "refusal",
        "pause_turn",
        "end_turn",
        "something_new",
    ] {
        let stream = around(&full_block(0, block.clone()), reason);
        let service = Service::streams([stream]);
        let answer = client_of(&service).respond(streamed(hello(ChatOptions::default())));
        run(check_no_local_call(answer)).unwrap_err();
        let service = Service::answers([message(json!([block]), reason)]);
        let answer = client_of(&service).respond(whole(hello(ChatOptions::default())));
        run(check_no_local_call(answer)).unwrap_err();
    }
}
