//! Reasoning that goes back to the service.

use std::time::Instant;

use agent_framework_core::ChatOptions;
use agent_framework_core::types::{Content, FunctionCall, Message, ReasoningContent};
use http::StatusCode;
use serde_json::{Value, json};

use crate::answers::{body, done, with};
use crate::foundry::{client_of, input_of, read, send};
use crate::requests::{Service, assistant, hello, map, whole};

const OLD_KEY: &str = "__foundry_reasoning_replay_item__";

fn item(id: &str) -> Value {
    json!({
        "type": "reasoning",
        "id": id,
        "response_id": "resp_1",
        "summary": [{"type": "summary_text", "text": "s", "extra": null}],
        "content": [],
        "status": null,
        "agent": "x",
    })
}

/// The item without its nulls and without a field that nobody asks for.
fn kept(id: &str) -> Value {
    json!({
        "type": "reasoning",
        "id": id,
        "response_id": "resp_1",
        "summary": [{"type": "summary_text", "text": "s"}],
        "content": [],
    })
}

fn replayed(properties: Value) -> Option<Value> {
    let mut thought = Content::from(ReasoningContent {
        id: Some("rs_1".into()),
        text: Some(String::new()),
        ..ReasoningContent::default()
    });
    thought.additional_properties = map(properties);
    let call = FunctionCall::new("call_1", "f", "{}").into();
    let result = Content::function_result("call_1", "r");
    let messages = vec![assistant(vec![thought, call]), Message::tool(vec![result])];
    input_of(messages)
        .ok()
        .map(|mut input| input.swap_remove(0))
}

#[test]
fn the_new_key_hides_the_old_one() {
    let (old, new) = (kept("rs_1"), item("rs_1"));
    assert_eq!(replayed(json!({ OLD_KEY: old })), Some(old.clone()));
    let mut expected = new.clone();
    expected.as_object_mut().unwrap().remove("agent");
    let both = json!({ OLD_KEY: old, "foundry": {"reasoning_item": new} });
    assert_eq!(replayed(both), Some(expected));
    let bad = json!({ OLD_KEY: old, "foundry": {"reasoning_item": {"id": "rs_1"}} });
    assert_eq!(replayed(bad), None);
    let other = json!({"foundry": {"reasoning_item": kept("rs_2")}});
    assert_eq!(replayed(other), None);
}

#[test]
fn an_item_without_nulls_is_kept_in_both_forms_of_an_answer() {
    let answer = with(json!({"output": [item("rs_1")]}));
    let service = Service::with(StatusCode::OK, &answer);
    let answer = send(&client_of(&service), whole(hello(ChatOptions::default()))).unwrap();
    let end = json!({"type": "response.completed", "response": {"id": "r", "status": "completed"}});
    let service = Service::with(StatusCode::OK, &json!(body(&[done(&item("rs_1")), end])));
    let stream = read(&client_of(&service), hello(ChatOptions::default()));
    for contents in [answer.messages[0].contents.clone(), stream.contents()] {
        let thought = contents.last().unwrap();
        assert_eq!(thought.additional_properties[OLD_KEY], kept("rs_1"));
        let new = &thought.additional_properties["foundry"]["reasoning_item"];
        assert_eq!(new, &kept("rs_1"));
    }
}

#[test]
fn many_items_take_linear_time() {
    let items: Vec<_> = (0..20_000).map(|n| item(&format!("rs_{n}"))).collect();
    let service = Service::with(StatusCode::OK, &with(json!({"output": items})));
    let start = Instant::now();
    let answer = send(&client_of(&service), whole(hello(ChatOptions::default()))).unwrap();
    assert!(start.elapsed().as_secs() < 10, "{:?}", start.elapsed());
    let contents = &answer.messages[0].contents;
    assert!(
        contents
            .iter()
            .all(|it| it.additional_properties.contains_key(OLD_KEY))
    );
}
