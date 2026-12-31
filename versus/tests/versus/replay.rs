//! Plays every saved scenario with a runner that sends the recorded requests again. This proves the way from the server to
//! the difference for all scenarios, and it shows how a runner in Rust joins the comparison.

use std::collections::BTreeMap;
use std::net::TcpStream;

use serde_json::{Value, from_value, json, to_value};
use versus::{
    LoadedScenario, Mode, Outcome, Result, Runner, TurnOutcome, differences, normalize, play,
};

use crate::{client, store};

/// Sends the requests of a saved outcome and returns its turns.
struct Replay {
    saved: BTreeMap<String, Value>,
}

impl Runner for Replay {
    fn run(&mut self, _: &LoadedScenario, mode: Mode, url: &str) -> Result<Vec<TurnOutcome>> {
        let saved = self.saved.get(mode.name()).unwrap().clone();
        let mut outcome: Outcome = from_value(saved).unwrap();
        for (number, turn) in outcome.turns.iter_mut().enumerate() {
            client::begin_turn(url, number);
            for call in std::mem::take(&mut turn.mcp) {
                client::read(call_tool(url, &call));
            }
            for request in std::mem::take(&mut turn.requests) {
                let open = client::send(url, &request.path, &request.headers, &request.body);
                if request.client_closed {
                    client::leave(open);
                } else {
                    client::read(open);
                }
            }
        }
        Ok(outcome.turns)
    }
}

/// Sends a recorded call of an MCP tool again. The record has only the form of its place in the trace.
fn call_tool(url: &str, recorded: &Value) -> TcpStream {
    let mut call = recorded["call"].clone();
    if let Some(place) = call.pointer_mut("/_meta/traceparent") {
        assert_eq!(*place, true);
        *place = format!("00-{}-{}-01", "a".repeat(32), "b".repeat(16)).into();
    }
    let path = format!("/mcp/{}", recorded["server"].as_str().unwrap());
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": call});
    client::send(url, &path, &BTreeMap::new(), &body)
}

/// The differences of all modes of a scenario, after `change` changed the saved results that the runner uses.
fn replay(name: &str, change: impl Fn(&mut Value)) -> Vec<String> {
    let store = store();
    let mut found = Vec::new();
    for scenario in store.scenarios(name).unwrap() {
        let expected = store.expected(&scenario.name).unwrap();
        let mut saved = expected.clone();
        saved.values_mut().for_each(&change);
        let mut runner = Replay { saved };
        for mode in &scenario.scenario.modes {
            let outcome = play(&mut runner, &scenario, *mode).unwrap();
            let actual = normalize(&to_value(outcome).unwrap());
            let differences = differences(expected.get(mode.name()).unwrap(), &actual);
            found.extend(
                differences
                    .iter()
                    .map(|difference| format!("{} {}{difference}", scenario.name, mode.name())),
            );
        }
    }
    found
}

#[test]
fn the_same_requests_and_answers_give_no_difference() {
    assert_eq!(replay("", |_| {}), Vec::<String>::new());
}

#[test]
fn a_changed_call_id_is_one_readable_line() {
    let found = replay("basics/one_tool", |outcome| {
        *outcome
            .pointer_mut("/turns/0/requests/1/body/input/2/call_id")
            .unwrap() = json!("call_other");
    });
    let place = ".turns[0].requests[1].body.input[2].call_id";
    let text = "expected \"call_1_0\", got \"call_other\"";
    assert_eq!(
        found,
        [
            format!("basics/one_tool whole{place}: {text}"),
            format!("basics/one_tool stream{place}: {text}"),
        ]
    );
}

#[test]
fn random_ids_get_names_and_a_wrong_link_stays_visible() {
    let outcome = |call: &str, result: &str| {
        normalize(&json!({
            "call": {"id": format!("af-call-{call}")},
            "result": {"id": format!("af-call-{result}"), "elapsed_seconds": 0.25},
        }))
    };
    let (one, two) = (
        "0f8fad5bd9cb469fa16570867728950e",
        "7c9e6679742540de944be07fc1f90ae7",
    );
    let good = outcome(one, one);
    let named = json!({"id": "af-call-<id-1>", "elapsed_seconds": "<time>"});
    assert_eq!(good.get("result"), Some(&named));
    assert_eq!(differences(&good, &outcome(two, two)), []);
    let wrong = differences(&good, &outcome(one, two));
    let paths: Vec<&str> = wrong
        .iter()
        .map(|difference| difference.path.as_str())
        .collect();
    assert_eq!(paths, [".result.id"]);
}

#[test]
fn the_order_of_keys_counts_where_the_model_reads_them_as_text() {
    let found = replay("basics/key_order", |outcome| {
        let request = outcome.pointer_mut("/turns/0/requests/0/body").unwrap();
        turn_around(request);
        let parameters = request.pointer_mut("/tools/0/parameters/properties");
        turn_around(parameters.unwrap());
    });
    let place = ".turns[0].requests[0].body.tools[0].parameters.properties.keys()";
    let text = r#"expected ["filter","shop"], got ["shop","filter"]"#;
    assert_eq!(
        found,
        [
            format!("basics/key_order whole{place}: {text}"),
            format!("basics/key_order stream{place}: {text}"),
        ]
    );
}

fn turn_around(value: &mut Value) {
    let object = value.as_object_mut().unwrap();
    *object = std::mem::take(object).into_iter().rev().collect();
}

#[test]
fn a_hash_is_hidden_only_when_it_covers_a_random_id() {
    let hash = |id: &str| {
        let history = json!({"coverage": {"fingerprint": "abc"}, "messages": [{"id": id}]});
        normalize(&history)
            .pointer("/coverage/fingerprint")
            .cloned()
    };
    assert_eq!(
        hash("0f8fad5bd9cb469fa16570867728950e"),
        Some(json!("<fingerprint>"))
    );
    assert_eq!(hash("msg_1_0"), Some(json!("abc")));
}
