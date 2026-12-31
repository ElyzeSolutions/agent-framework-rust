//! A reader that shows a stream live knows what each text is for, where it belongs and where it ends.

use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, Content, MergeMode, Message, Phase, TextState,
};
use agent_framework_core::{ChatOptions, ChatRequest};
use agent_framework_openai::client::{Environment, OpenAiChatClient};
use serde_json::{Value, json};

use crate::answers::{
    added, answer, context, delta, done, read, set, stream, types, whole, whole_part,
};

fn message(id: &str, phase: &str, text: &str) -> Value {
    json!({
        "type": "message",
        "id": id,
        "phase": phase,
        "role": "assistant",
        "content": [{"type": "output_text", "text": text, "annotations": []}],
    })
}

fn call(arguments: &str) -> Value {
    json!({
        "type": "function_call",
        "id": "fc_1",
        "call_id": "call_1",
        "name": "look",
        "arguments": arguments,
    })
}

/// Where an update belongs: the item, the part, whether it is open, and the phase.
fn place(update: &ChatResponseUpdate) -> Option<(&str, u32, TextState, &str)> {
    let place = update.place.as_ref()?;
    let phase = update.phase.as_ref().map_or("", Phase::as_str);
    Some((&place.item_id, place.part, place.state, phase))
}

/// The id of a message, its phase, the types of its contents, and its text.
type Facts<'a> = (Option<&'a str>, Option<Phase>, Vec<&'a str>, String);

fn phases(answer: &ChatResponse) -> Vec<Facts<'_>> {
    let messages = answer.messages.iter();
    let facts = messages.map(|it| {
        let id = it.message_id.as_deref();
        (id, it.phase(), types(&it.contents), it.text())
    });
    facts.collect()
}

const COMMENT: &str = "I look at the file.";
const FINAL: &str = "It is empty.";

fn events() -> Vec<Value> {
    let mut started = message("msg_1", "commentary", "");
    set(&mut started, json!({"content": []}));
    vec![
        added(&started),
        delta("output_text", "msg_1", "I look "),
        delta("output_text", "msg_1", "at the file."),
        whole_part("output_text", "msg_1", "text", COMMENT),
        done(&message("msg_1", "commentary", COMMENT)),
        added(&call("")),
        delta("function_call_arguments", "fc_1", "{}"),
        whole_part("function_call_arguments", "fc_1", "arguments", "{}"),
        done(&call("{}")),
        added(&message("msg_2", "final_answer", "")),
        delta("output_text", "msg_2", FINAL),
        whole_part("output_text", "msg_2", "text", FINAL),
        done(&message("msg_2", "final_answer", FINAL)),
    ]
}

#[test]
fn a_comment_a_call_and_the_answer_are_told_apart() {
    let streamed = stream(&events());
    let found: Vec<_> = streamed.updates.iter().map(place).collect();
    let (open, end) = (TextState::Open, TextState::Done);
    let comment = |state| Some(("msg_1", 0, state, "commentary"));
    let last = |state| Some(("msg_2", 0, state, "final_answer"));
    let mut expected = vec![None, comment(open), comment(open), comment(end), None];
    expected.extend([None; 4]);
    expected.extend([None, last(open), last(end), None]);
    assert_eq!(found, expected);
    // A program that only adds the texts of the updates shows each one once.
    let texts = streamed.updates.iter().map(ChatResponseUpdate::text);
    assert_eq!(texts.collect::<String>(), format!("{COMMENT}{FINAL}"));

    let whole = whole(json!([
        message("msg_1", "commentary", COMMENT),
        call("{}"),
        message("msg_2", "final_answer", FINAL),
    ]));
    let expected = [
        (
            Some("msg_1"),
            Some(Phase::COMMENTARY),
            vec!["text", "function_call"],
            COMMENT.to_owned(),
        ),
        (
            Some("msg_2"),
            Some(Phase::FINAL_ANSWER),
            vec!["text"],
            FINAL.to_owned(),
        ),
    ];
    assert_eq!(phases(streamed.answer()), expected);
    assert_eq!(phases(&whole), expected);
}

/// The model works worse when it does not see again which text was a comment.
#[test]
fn the_next_request_has_the_phases() {
    let client = OpenAiChatClient::builder()
        .environment(Environment::empty())
        .api_key("test-key")
        .model("test-model")
        .build()
        .unwrap();
    let streamed = stream(&events()).end.unwrap();
    let output = json!([
        message("msg_1", "commentary", COMMENT),
        call("{}"),
        message("msg_2", "final_answer", FINAL),
    ]);
    for answer in [streamed, whole(output)] {
        // A session keeps its messages as JSON.
        let saved = serde_json::to_string(&answer.messages).unwrap();
        let mut messages: Vec<Message> = serde_json::from_str(&saved).unwrap();
        let result = Content::function_result("call_1", "");
        messages.insert(1, Message::tool(vec![result]));
        let options = ChatOptions {
            store: Some(false),
            ..ChatOptions::default()
        };
        let body = client.prepare(&ChatRequest::new(messages, options));
        let input = body.unwrap().input;
        let texts: Vec<_> = input
            .iter()
            .filter(|item| item["type"] == "message")
            .map(|item| (&item["phase"], &item["content"][0]["text"]))
            .collect();
        assert_eq!(
            texts,
            [
                (&json!("commentary"), &json!(COMMENT)),
                (&json!("final_answer"), &json!(FINAL)),
            ]
        );
    }
}

#[test]
fn a_model_without_phases_has_none() {
    let mut item = message("msg_1", "", "Hello");
    for phase in [json!(null), json!(""), json!(5)] {
        set(&mut item, json!({"phase": phase}));
        let read = stream(&[
            added(&item),
            delta("output_text", "msg_1", "Hello"),
            done(&item),
        ]);
        assert!(read.updates.iter().all(|update| update.phase.is_none()));
        assert_eq!(read.answer().messages[0].phase(), None);
        assert_eq!(whole(json!([item])).messages[0].phase(), None);
    }
}

#[test]
fn a_phase_can_come_at_the_end_of_the_message() {
    let read = stream(&[
        delta("output_text", "msg_1", "Hello"),
        whole_part("output_text", "msg_1", "text", "Hello"),
        done(&message("msg_1", "final_answer", "Hello")),
    ]);
    assert_eq!(read.updates[2].phase, Some(Phase::FINAL_ANSWER));
    let [message] = read.answer().messages.as_slice() else {
        panic!("{:?}", read.answer())
    };
    assert_eq!(message.phase(), Some(Phase::FINAL_ANSWER));
    assert_eq!(message.text(), "Hello");
}

/// The end of a text has all letters again. They count when they are not the same.
#[test]
fn another_text_at_the_end_replaces_the_parts() {
    for (kind, field) in [("output_text", "text"), ("refusal", "refusal")] {
        for (last, expected) in [("Hello", None), ("Hello!", Some("Hello!")), ("", Some(""))] {
            let read = stream(&[
                delta(kind, "msg_1", "Hel"),
                delta(kind, "msg_1", "lo"),
                whole_part(kind, "msg_1", field, last),
            ]);
            let end = &read.updates[2];
            assert_eq!(end.message_id.as_deref(), Some("msg_1"));
            assert_eq!(end.place.as_ref().unwrap().state, TextState::Done);
            let texts = end.contents.iter();
            let found: Vec<_> = texts.map(|it| (it.as_text(), it.merge_mode)).collect();
            let expected = expected.map(|text| (Some(text), Some(MergeMode::Replace)));
            assert_eq!(found, expected.into_iter().collect::<Vec<_>>(), "{last:?}");
            assert_eq!(read.answer().text(), last);
        }
    }
}

/// The part of a message as its own event.
fn part_event(step: &str, part: &Value) -> Value {
    json!({
        "type": format!("response.content_part.{step}"),
        "item_id": "msg_1",
        "output_index": 0,
        "content_index": 0,
        "part": part,
    })
}

#[test]
fn a_text_can_come_only_at_the_end() {
    let item = message("msg_1", "final_answer", "Hello");
    let part = &item["content"][0];
    let empty = json!({"type": "output_text", "text": "", "annotations": []});
    let cases = [
        // Only the finished message.
        vec![done(&item)],
        vec![added(&message("msg_1", "final_answer", "")), done(&item)],
        // Also only the finished part.
        vec![part_event("done", part), done(&item)],
        vec![
            part_event("added", &empty),
            part_event("done", part),
            done(&item),
        ],
        // Letters without an end.
        vec![delta("output_text", "msg_1", "Hello"), done(&item)],
        vec![
            delta("output_text", "msg_1", "Hel"),
            part_event("done", part),
            done(&item),
        ],
    ];
    for events in cases {
        let read = stream(&events);
        assert_eq!(read.answer().text(), "Hello", "{events:?}");
        let ends = read.updates.iter().filter(|update| {
            let place = update.place.as_ref();
            place.is_some_and(|place| place.state == TextState::Done)
        });
        assert!(ends.count() >= 1, "{events:?}");
        assert_eq!(read.answer().messages[0].phase(), Some(Phase::FINAL_ANSWER));
    }
}

/// An empty copy at the end is no reason to take a text away.
#[test]
fn an_empty_copy_takes_no_text_away() {
    let mut item = message("msg_1", "final_answer", "");
    let empty = item["content"][0].clone();
    for events in [
        vec![
            delta("output_text", "msg_1", "Hello"),
            part_event("done", &empty),
            done(&item),
        ],
        vec![delta("output_text", "msg_1", "Hello"), done(&item)],
    ] {
        assert_eq!(stream(&events).answer().text(), "Hello");
    }
    set(&mut item, json!({"content": null}));
    let read = stream(&[delta("output_text", "msg_1", "Hello"), done(&item)]);
    assert_eq!(read.answer().text(), "Hello");
}

/// A message can have more than one part, and each of them has its own end.
#[test]
fn a_finished_message_brings_all_its_parts() {
    let mut item = message("msg_1", "final_answer", "one ");
    let parts = json!([
        {"type": "output_text", "text": "one "},
        {"type": "part_of_tomorrow"},
        {"type": "refusal", "refusal": "two"},
    ]);
    set(&mut item, json!({"content": parts}));
    let read = stream(&[done(&item)]);
    let contents = read.contents();
    let texts: Vec<_> = contents.iter().map(Content::as_text).collect();
    // The part that nobody knows has no text, and it keeps its place.
    assert_eq!(texts, [Some("one "), None, Some("two")]);
    assert_eq!(read.updates[0].place.as_ref().unwrap().part, 2);
}

/// Some services send texts without ids. No text takes another one away.
#[test]
fn texts_without_ids_are_all_there() {
    let item = |text: &str| {
        json!({
            "type": "message",
            "content": [{"type": "output_text", "text": text}],
        })
    };
    let at = |place: i64, mut event: Value| {
        set(&mut event, json!({"output_index": place, "item_id": null}));
        event
    };
    let only_at_the_end = [at(0, done(&item("one "))), at(1, done(&item("two")))];
    let as_a_whole = [
        at(0, whole_part("output_text", "", "text", "one ")),
        at(0, done(&item("one "))),
        at(1, whole_part("output_text", "", "text", "two")),
        at(1, done(&item("two"))),
    ];
    let without_any_place =
        ["one ", "two"].map(|text| json!({"type": "response.output_text.done", "text": text}));
    let with_letters = ["one ", "two"].map(|text| {
        [
            json!({"type": "response.output_text.delta", "delta": text}),
            json!({"type": "response.output_text.done", "text": text}),
        ]
    });
    for events in [
        only_at_the_end.as_slice(),
        &as_a_whole,
        &without_any_place,
        with_letters.as_flattened(),
    ] {
        let read = stream(events);
        let texts: String = read
            .contents()
            .iter()
            .filter_map(|content| content.as_text().map(str::to_owned))
            .collect();
        assert_eq!(texts, "one two", "{events:?}");
        assert!(read.updates.iter().all(|update| update.place.is_none()));
    }
}

/// The run must get each call, and it must get it once.
#[test]
fn a_call_can_come_only_at_its_start_and_its_end() {
    let arguments = r#"{"path":"a.txt"}"#;
    let end = done(&call(arguments));
    let cases = [
        vec![end.clone()],
        vec![added(&call("")), end.clone()],
        vec![added(&call(arguments)), end.clone()],
        vec![added(&call("")), end.clone(), end.clone()],
        // The events of the arguments say nothing.
        vec![
            added(&call("")),
            delta("function_call_arguments", "fc_1", ""),
            end.clone(),
        ],
        // The usual way.
        vec![
            added(&call("")),
            delta("function_call_arguments", "fc_1", arguments),
            whole_part("function_call_arguments", "fc_1", "arguments", arguments),
            end,
        ],
    ];
    let whole = read(&answer(json!([call(arguments)])), &context()).unwrap();
    let expected = whole.messages[0].contents[0].as_function_call().unwrap();
    for events in cases {
        let read = stream(&events);
        let contents = read.contents();
        let [content] = contents.as_slice() else {
            panic!("{contents:?} from {events:?}")
        };
        let found = content.as_function_call().unwrap();
        assert_eq!(found.call_id, expected.call_id);
        assert_eq!(found.name, expected.name);
        assert_eq!(found.arguments, expected.arguments, "{events:?}");
        assert!(!found.informational_only);
    }
}

#[test]
fn a_call_without_a_name_or_an_id_never_reaches_the_run() {
    for fields in [
        json!({"name": null}),
        json!({"name": ""}),
        json!({"call_id": null}),
        json!({"call_id": ""}),
    ] {
        let mut item = call("{}");
        set(&mut item, fields);
        let read = stream(&[added(&item), done(&item)]);
        assert!(read.updates.iter().all(|update| update.contents.is_empty()));
    }
}

/// A token says where another stream goes on. Only an answer in the background can go on without its first stream.
#[test]
fn each_update_of_an_answer_in_the_background_has_its_position() {
    for background in [json!(true), json!(false), json!(null)] {
        let mut events = vec![
            json!({"type": "response.created", "response": {
                "id": "resp_1", "status": "in_progress", "background": background,
            }}),
            delta("output_text", "msg_1", "Hello"),
            whole_part("output_text", "msg_1", "text", "Hello"),
        ];
        for (number, event) in (0..).zip(&mut events) {
            set(event, json!({"sequence_number": number}));
        }
        let read = stream(&events);
        let positions: Vec<_> = read
            .updates
            .iter()
            .map(|update| {
                let token = update.continuation_token.as_ref()?;
                assert_eq!(token.0["response_id"], "resp_1");
                token.0["sequence_number"].as_u64()
            })
            .collect();
        if background == true {
            assert_eq!(positions, [Some(0), Some(1), Some(2)]);
        } else {
            assert_eq!(positions, [Some(0), None, None]);
        }
        assert_eq!(read.answer().continuation_token, None);
    }
}
