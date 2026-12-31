//! `EventStream`: the rules that the events of each run keep.

use std::collections::BTreeSet;

use agent_framework_ag_ui::{AgUiAgent, AgUiOptions};
use serde_json::{Value, json};

use super::contents::function_result;
use super::flow::{of_type, types};
use super::run::{Stub, call, play};
use super::values::{AsValue, has, items, last, text};

/// `assert_bookends`
pub fn bookends(events: &Value) {
    let types = types(events);
    assert_eq!(types.first().map(String::as_str), Some("RUN_STARTED"));
    assert_eq!(types.last().map(String::as_str), Some("RUN_FINISHED"));
}

/// `assert_no_run_error`
pub fn no_error(events: &Value) {
    assert_eq!(of_type(events, "RUN_ERROR"), json!([]));
}

/// `assert_strict_types`
pub fn exactly(events: &Value, expected: &[&str]) {
    assert_eq!(types(events), expected);
}

/// `assert_ordered_types`: other events can stand between these.
pub fn in_order(events: &Value, expected: &[&str]) {
    let actual = types(events);
    let mut rest = actual.iter();
    for name in expected {
        assert!(
            rest.any(|actual| actual == name),
            "{name} is not in its place: {actual:?}"
        );
    }
}

/// `assert_has_type`
pub fn has_type(events: &Value, name: &str) {
    assert!(
        types(events).iter().any(|actual| actual == name),
        "{name} is missing: {events}"
    );
}

/// Each start has one end, after it.
fn balanced(events: &Value, kind: &str, id: &str) {
    let (mut started, mut open) = (BTreeSet::new(), BTreeSet::new());
    for event in items(events) {
        let id = text(&event[id]);
        if event["type"] == format!("{kind}_START") {
            assert!(started.insert(id.clone()), "{id} starts again");
            open.insert(id);
        } else if event["type"] == format!("{kind}_END") {
            assert!(open.remove(&id), "{id} ends without a start");
        } else if event["type"] == format!("{kind}_CONTENT") {
            assert!(open.contains(&id), "{id} is not open");
        }
    }
    assert!(open.is_empty(), "without an end: {open:?}");
}

/// `assert_text_messages_balanced` and `assert_message_ids_consistent`
pub fn texts_balanced(events: &Value) {
    balanced(events, "TEXT_MESSAGE", "messageId");
}

/// `assert_tool_calls_balanced`
pub fn calls_balanced(events: &Value) {
    balanced(events, "TOOL_CALL", "toolCallId");
}

/// All rules of a good run.
pub fn sound(events: &Value) {
    bookends(events);
    no_error(events);
    texts_balanced(events);
    calls_balanced(events);
}

/// `first(event_type)`
pub fn first(events: &Value, name: &str) -> Value {
    let events = of_type(events, name);
    let first = items(&events).next();
    first.unwrap_or_else(|| panic!("no event {name}")).clone()
}

/// `last(event_type)`
pub fn latest(events: &Value, name: &str) -> Value {
    last(&of_type(events, name))
}

/// `snapshot()`
pub fn state_in(events: &Value) -> Value {
    latest(events, "STATE_SNAPSHOT")["snapshot"].clone()
}

/// `messages_snapshot()`
pub fn messages_in(events: &Value) -> Value {
    latest(events, "MESSAGES_SNAPSHOT")["messages"].clone()
}

/// `run_finished_interrupts()`
pub fn interrupts_in(events: &Value) -> Value {
    let end = latest(events, "RUN_FINISHED");
    assert!(!has(&end, "interrupt"));
    assert_eq!(end["outcome"]["type"], "interrupt", "{end}");
    end["outcome"]["interrupts"].clone()
}

/// The run ended, and nobody has to answer.
pub fn is_over(events: &Value) {
    let end = latest(events, "RUN_FINISHED");
    assert!(!has(&end, "outcome"), "{end}");
}

/// Updates of an agent, one for each list of contents.
pub fn updates(contents: &[Value]) -> Value {
    let update = |contents: &Value| json!({"contents": contents, "role": "assistant"});
    contents.iter().map(update).collect()
}

/// The agent says this.
pub fn said(text: &str) -> Value {
    json!([{"type": "text", "text": text}])
}

/// The agent wants this call.
pub fn called(name: &str, call_id: &str, arguments: impl Into<Value>) -> Value {
    json!([call(name, call_id, arguments)])
}

/// The call gave this.
pub fn gave(call_id: &str, result: impl AsValue) -> Value {
    json!([function_result(call_id, result)])
}

/// The events of a run of a stub with these updates.
pub async fn play_stub(contents: &[Value], options: AgUiOptions, input: &Value) -> Value {
    let stub = Stub::new(&updates(contents));
    play(&AgUiAgent::with_options(stub, options), input).await
}
