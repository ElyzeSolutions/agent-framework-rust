//! The model server generates the same events as the real service. The scenarios in `recorded/` hold what the service sent.

use std::collections::BTreeMap;

use serde_json::{Map, Value, from_value, json};
use versus::{ModelServer, Script};

use crate::{client, store};

/// Random values, the envelope, which repeats the request, and the pieces of a text.
const NOT_COMPARED: [&str; 5] = [
    "delta",
    "item_id",
    "obfuscation",
    "response",
    "sequence_number",
];

/// The scripted form of a finished item.
fn scripted(item: &Value) -> Value {
    match item["type"].as_str().unwrap() {
        "message" => {
            let part = &item["content"][0];
            if part["annotations"] == json!([]) {
                json!({"text": part["text"]})
            } else {
                json!({"cited_text": {"text": part["text"], "citations": part["annotations"]}})
            }
        }
        "reasoning" => {
            let parts = item["summary"].as_array().unwrap().iter();
            let summary: Vec<&Value> = parts.map(|part| &part["text"]).collect();
            json!({"reasoning": {"summary": summary}})
        }
        _ => json!({"hosted": item}),
    }
}

fn generated(items: &[Value]) -> Vec<Value> {
    let turns = json!([{"input": "Hi", "model": [{"items": items}]}]);
    let scenario = from_value(json!({"why": "a test", "turns": turns})).unwrap();
    let server = ModelServer::start(Script::of(&scenario)).unwrap();
    let body = json!({"model": "test-model", "stream": true});
    let open = client::send(&server.url(), "/v1/responses", &BTreeMap::new(), &body);
    client::events(&client::read(open).1)
}

fn comparable(event: &Value) -> Value {
    let mut fields: Map<String, Value> = event.as_object().unwrap().clone();
    fields.retain(|name, _| !NOT_COMPARED.contains(&name.as_str()));
    if let Some(item) = fields.get_mut("item").and_then(Value::as_object_mut) {
        item.retain(|name, _| name != "id");
    }
    Value::Object(fields)
}

#[test]
fn generated_events_are_the_events_of_the_service() {
    let scenarios = store().scenarios("recorded/").unwrap();
    assert!(!scenarios.is_empty());
    for loaded in &scenarios {
        let raw = loaded.scenario.turns[0].model[0].raw.as_ref().unwrap();
        let output = &raw.events.last().unwrap()["response"]["output"];
        let items: Vec<Value> = output.as_array().unwrap().iter().map(scripted).collect();
        let generated = generated(&items);
        for (real, own) in raw.events.iter().zip(&generated) {
            assert_eq!(comparable(own), comparable(real), "{}", loaded.name);
        }
        assert_eq!(generated.len(), raw.events.len(), "{}", loaded.name);
    }
}
