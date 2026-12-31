//! The JSON of the official package, see `examples/make.py`.

use agent_framework_chatkit::types::{ItemKind, Thread, ThreadItem, ThreadStreamEvent};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

const ITEMS: &str = include_str!("examples/items.json");
const THREADS: &str = include_str!("examples/threads.json");
const EVENTS: &str = include_str!("examples/events.json");

fn read_and_write<T: DeserializeOwned + Serialize>(examples: &str) -> Vec<T> {
    let examples: Vec<Value> = serde_json::from_str(examples).unwrap();
    assert_ne!(examples.len(), 0);
    let read = examples.iter().map(|example| {
        let value: T = serde_json::from_value(example.clone()).unwrap();
        assert_eq!(serde_json::to_value(&value).unwrap(), *example);
        value
    });
    read.collect()
}

#[test]
fn items_have_the_form_of_the_package() {
    let items = read_and_write::<ThreadItem>(ITEMS);
    for item in &items {
        assert!(!matches!(item.kind, ItemKind::Unknown(_)), "{item:?}");
    }
    let mut kinds: Vec<_> = items.iter().map(|item| item.kind.type_name()).collect();
    kinds.sort_unstable();
    kinds.dedup();
    assert_eq!(kinds.len(), 11, "{kinds:?}");
}

#[test]
fn threads_have_the_form_of_the_package() {
    read_and_write::<Thread>(THREADS);
}

#[test]
fn events_have_the_form_of_the_package() {
    let events = read_and_write::<ThreadStreamEvent>(EVENTS);
    for event in &events {
        assert!(!matches!(event, ThreadStreamEvent::Unknown(_)), "{event:?}");
    }
}

#[test]
fn an_unknown_type_stays_as_it_is() {
    let example = json!([{
        "id": "x1",
        "thread_id": "thr_1",
        "created_at": "2026-01-02T03:04:05Z",
        "type": "of_a_newer_version",
        "more": {"a": [1, null]},
    }]);
    let items = read_and_write::<ThreadItem>(&example.to_string());
    assert_eq!(items[0].kind.type_name(), "of_a_newer_version");
}

#[test]
fn a_known_type_with_a_mistake_is_an_error() {
    let mut item: Value = serde_json::from_str::<Vec<Value>>(ITEMS).unwrap().remove(0);
    item["content"] = json!("no list");
    let error = serde_json::from_value::<ThreadItem>(item.clone()).unwrap_err();
    assert!(error.to_string().contains("sequence"), "{error}");
    item.as_object_mut().unwrap().remove("type");
    serde_json::from_value::<ThreadItem>(item).unwrap_err();
}
