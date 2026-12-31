//! A text, with and without a reasoning before it.

use agent_framework_core::ChatOptions;
use agent_framework_core::types::{
    ChatResponseUpdate, ContentKind, FinishReason, Role, UsageDetails,
};
use serde_json::{Value, json};

use super::events::{
    CREATED, TIME, about, answer, at, completed, contents, message, stream, whole,
};
use crate::answers::set;
use crate::requests::{hello, open};

const ID: &str = "resp_67d329fbc87c81919f8952fe71dafc96029dabe3ee19bb77";
const TEXT: &str = "Hello! How can I assist you today?";
const LETTERS: [&str; 9] = [
    "Hello", "!", " How", " can", " I", " assist", " you", " today", "?",
];

fn short() -> ChatOptions {
    ChatOptions {
        max_tokens: Some(20),
        temperature: Some(0.5),
        ..ChatOptions::default()
    }
}

/// The body of a request with these fields and one message.
fn wanted(fields: Value) -> Value {
    let mut body = json!({
        "model": "test-model",
        "input": [{
            "type": "message",
            "role": "user",
            "content": [{"type": "input_text", "text": "Hello"}],
        }],
    });
    set(&mut body, fields);
    body
}

fn has_tokens(usage: Option<&UsageDetails>, [input, output]: [i64; 2]) {
    let usage = usage.unwrap();
    assert_eq!(usage.get(UsageDetails::INPUT), Some(input));
    assert_eq!(usage.get(UsageDetails::OUTPUT), Some(output));
    assert_eq!(usage.get(UsageDetails::TOTAL), Some(input + output));
}

/// The body without the fields that the client always sends.
fn sent(body: &Value) -> Value {
    let mut body = body.clone();
    for name in ["store", "include"] {
        body.as_object_mut().unwrap().remove(name);
    }
    body
}

#[test]
fn basic_request_response_non_streaming() {
    let (_, item) = message("msg_1", 0, &LETTERS);
    let mut given = answer(ID, "completed", json!([item]));
    let usage = json!({
        "input_tokens": 26,
        "input_tokens_details": {"cached_tokens": 0},
        "output_tokens": 10,
        "output_tokens_details": {"reasoning_tokens": 0},
        "total_tokens": 36,
    });
    set(&mut given, json!({"usage": usage, "store": true}));
    let (body, read) = whole(&given, hello(short()));
    let options = json!({"temperature": 0.5, "max_output_tokens": 20, "stream": false});
    assert_eq!(sent(&body), wanted(options));

    assert_eq!(read.response_id.as_deref(), Some(ID));
    assert_eq!(read.conversation_id.as_deref(), Some(ID));
    assert_eq!(read.model.as_deref(), Some("gpt-4o-mini-2024-07-18"));
    assert!(read.created_at.as_deref().unwrap().starts_with(TIME));
    assert_eq!(read.finish_reason, Some(FinishReason::STOP));
    assert_eq!(read.messages[0].role, Role::ASSISTANT);
    assert_eq!(contents(&read).len(), 1);
    assert_eq!(read.text(), TEXT);
    has_tokens(read.usage_details.as_ref(), [26, 10]);
}

#[test]
fn basic_request_response_streaming() {
    let (letters, item) = message("msg_1", 0, &LETTERS);
    let mut events = vec![
        about("created", answer(ID, "in_progress", json!([]))),
        about("in_progress", answer(ID, "in_progress", json!([]))),
    ];
    events.extend(letters);
    events.push(completed(ID, json!([item]), [26, 10]));
    let seen = stream(&events, hello(short()));
    let options = json!({"temperature": 0.5, "max_output_tokens": 20, "stream": true});
    assert_eq!(sent(&seen.body), wanted(options));

    assert_eq!(seen.updates.len(), 17);
    let (last, others) = seen.updates.split_last().unwrap();
    assert_eq!(last.finish_reason, Some(FinishReason::STOP));
    assert!(others.iter().all(|update| update.finish_reason.is_none()));
    // The letters arrive one by one.
    let live: Vec<_> = seen.updates[4..13]
        .iter()
        .map(ChatResponseUpdate::text)
        .collect();
    assert_eq!(live, LETTERS);

    let read = seen.answer();
    assert_eq!(read.text(), TEXT);
    assert_eq!(contents(read).len(), 1);
    assert_eq!(read.response_id.as_deref(), Some(ID));
    assert_eq!(read.conversation_id.as_deref(), Some(ID));
    assert_eq!(read.model.as_deref(), Some("gpt-4o-mini-2024-07-18"));
    assert!(read.created_at.as_deref().unwrap().starts_with(TIME));
    assert_eq!(read.finish_reason, Some(FinishReason::STOP));
    has_tokens(read.usage_details.as_ref(), [26, 10]);
}

#[test]
fn basic_reasoning_response_streaming() {
    const THOUGHT: [&str; 6] = ["**Calcul", "ating", " a", " simple", " sum", "**"];
    let place = json!({"item_id": "rs_1", "summary_index": 0});
    let with = |kind: &str, fields: Value| {
        let mut event = at(kind, 0, place.clone());
        set(&mut event, fields);
        event
    };
    let part = |text: &str| json!({"part": {"type": "summary_text", "text": text}});
    let all = THOUGHT.concat();
    let summary = json!([{"type": "summary_text", "text": all}]);
    let thought = json!({"id": "rs_1", "type": "reasoning", "summary": summary});
    let started = json!({"item": {"id": "rs_1", "type": "reasoning", "summary": []}});
    let mut events = vec![
        about("created", answer(ID, "in_progress", json!([]))),
        about("in_progress", answer(ID, "in_progress", json!([]))),
        at("output_item.added", 0, started),
        with("reasoning_summary_part.added", part("")),
    ];
    events.extend(THOUGHT.map(|text| with("reasoning_summary_text.delta", json!({"delta": text}))));
    events.extend([
        with("reasoning_summary_text.done", json!({"text": all})),
        with("reasoning_summary_part.done", part(&all)),
        at("output_item.done", 0, json!({"item": thought})),
    ]);
    let (letters, item) = message("msg_1", 1, &["The sum", " is", " 15."]);
    events.extend(letters);
    events.push(completed(ID, json!([thought, item]), [17, 122]));

    let reasoning = json!({"effort": "low", "summary": "detailed"});
    let seen = stream(&events, hello(open(json!({"reasoning": reasoning}))));
    assert_eq!(seen.body["reasoning"], reasoning);
    assert_eq!(seen.text(), "The sum is 15.");
    let live: Vec<_> = seen.updates[4..10]
        .iter()
        .flat_map(|update| &update.contents)
        .map(|content| content.as_reasoning().unwrap().text.clone().unwrap())
        .collect();
    assert_eq!(live, THOUGHT);

    let read = seen.answer();
    assert_eq!(read.text(), "The sum is 15.");
    let [thought, text] = contents(read) else {
        panic!("{read:?}")
    };
    let thought = thought.as_reasoning().unwrap();
    assert_eq!(thought.text.as_deref(), Some(&*all));
    assert_eq!(text.as_text(), Some("The sum is 15."));
    has_tokens(read.usage_details.as_ref(), [17, 122]);
}

/// Some services send `null` for a field that OpenAI leaves out, and no `content_index`.
#[test]
fn reasoning_item_null_status_streaming() {
    const THOUGHT: &str = "First, let's analyze the problem.";
    let item = |text: &str| json!({"item": {"id": "rs_1", "type": "reasoning", "status": null, "text": text}});
    let letters = |text: &str, status: Value| {
        let mut event = at("reasoning_text.delta", 0, status);
        set(&mut event, json!({"item_id": "rs_1", "delta": text}));
        event
    };
    let mut events = vec![
        about("created", answer(ID, "in_progress", json!([]))),
        at("output_item.added", 0, item("")),
        letters("First, ", json!({"status": null})),
        letters("let's analyze ", json!({})),
        letters("the problem.", json!({})),
        at(
            "reasoning_text.done",
            0,
            json!({"item_id": "rs_1", "text": THOUGHT}),
        ),
        at("output_item.done", 0, item(THOUGHT)),
    ];
    let (mut answer, whole) = message("msg_1", 1, &["The solution is 42."]);
    set(&mut answer[0]["item"], json!({"status": null}));
    events.extend(answer);
    events.push(completed(ID, json!([whole]), [10, 25]));
    let count = events.len();

    let seen = stream(&events, hello(ChatOptions::default()));
    assert_eq!(seen.updates.len(), count);
    let read = seen.answer();
    let thoughts: String = contents(read)
        .iter()
        .filter_map(|content| content.as_reasoning()?.text.clone())
        .collect();
    assert_eq!(thoughts, THOUGHT);
    assert_eq!(read.text(), "The solution is 42.");
}

#[test]
fn streaming_response_with_queued_update_handles_correctly() {
    let (_, item) = message("msg_1", 0, &["Done"]);
    let events = [
        about("created", answer(ID, "in_progress", json!([]))),
        about("queued", answer(ID, "queued", json!([]))),
        about("completed", answer(ID, "completed", json!([item]))),
    ];
    let seen = stream(&events, hello(ChatOptions::default()));
    assert_eq!(seen.updates.len(), 3);
    let read = seen.answer();
    assert_eq!(read.response_id.as_deref(), Some(ID));
    assert_eq!(read.finish_reason, Some(FinishReason::STOP));
}

/// The next turn must not point to an answer that the service did not keep.
#[test]
fn conversation_id_when_store_disabled_returns_null_streaming() {
    let (letters, item) = message("msg_1", 0, &["Hello", "!"]);
    let mut events = vec![about("created", answer(ID, "in_progress", json!([])))];
    events.extend(letters);
    events.push(completed(ID, json!([item]), [26, 10]));
    let options = ChatOptions {
        store: Some(false),
        ..ChatOptions::default()
    };
    let seen = stream(&events, hello(options));
    assert_eq!(seen.body["store"], false);
    assert_eq!(seen.text(), "Hello!");
    assert!(seen.updates.iter().all(|it| it.conversation_id.is_none()));
    assert_eq!(seen.answer().conversation_id, None);
    assert_eq!(seen.answer().response_id.as_deref(), Some(ID));
    let created = seen.answer().created_at.as_deref().unwrap();
    assert!(created.starts_with(TIME), "{CREATED} {created}");
    let usage = seen.parts(|kind| match kind {
        ContentKind::Usage(usage) => Some(usage.clone()),
        _ => None,
    });
    assert!(usage.len() <= 1, "{usage:?}");
}
