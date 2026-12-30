//! Plays every saved scenario with a runner that sends the recorded requests again. This proves the way from the server to
//! the difference for all scenarios, and it shows how a runner in Rust joins the comparison.

use std::collections::BTreeMap;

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
            for request in std::mem::take(&mut turn.requests) {
                let open = client::send(url, &request.path, &request.headers, &request.body);
                if !request.client_closed {
                    client::read(open);
                }
            }
        }
        Ok(outcome.turns)
    }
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
