//! A store can give back something else than it got. That is an error, or a wrong text, and never a panic.

use agent_framework_blocks::{Answer, Cutter, End};
use serde_json::{Value, json};

use crate::random::Random;
use crate::support::rules;

/// The paths of all numbers in a JSON value.
fn numbers(value: &Value, path: &str, all: &mut Vec<String>) {
    match value {
        Value::Number(_) => all.push(path.to_owned()),
        Value::Array(items) => {
            for (at, item) in items.iter().enumerate() {
                numbers(item, &format!("{path}/{at}"), all);
            }
        }
        Value::Object(fields) => {
            for (name, field) in fields {
                numbers(field, &format!("{path}/{name}"), all);
            }
        }
        _ => {}
    }
}

/// The value again and again, each time with another number at one place.
fn damaged(value: &Value) -> Vec<Value> {
    let mut paths = Vec::new();
    numbers(value, "", &mut paths);
    let mut all = Vec::new();
    for path in paths {
        for number in [0, 1, 2, 5, 40, u64::MAX / 2, u64::MAX] {
            let mut copy = value.clone();
            *copy.pointer_mut(&path).expect("a number") = number.into();
            all.push(copy);
        }
    }
    all
}

#[test]
fn a_damaged_cutter_gives_an_error_or_goes_on() {
    let mut refused = 0;
    for seed in 0..150 {
        let mut random = Random::new(seed);
        let (text, more) = (random.wild(), random.wild());
        let mut cutter = Cutter::new(rules());
        for part in random.cut(&text) {
            cutter.push(part);
            cutter.flush();
            let state = serde_json::to_value(&cutter).expect("JSON");
            for state in damaged(&state) {
                let Ok(mut cutter) = serde_json::from_value::<Cutter>(state) else {
                    refused += 1;
                    continue;
                };
                for part in more.split_inclusive(' ') {
                    cutter.push(part);
                    cutter.flush();
                }
                cutter.finish(End::Complete);
            }
        }
    }
    assert!(refused > 1_000, "{refused}");
}

#[test]
fn a_place_inside_of_a_letter_is_an_error() {
    let mut cutter = Cutter::new(rules());
    cutter.push("\u{fc}ber uns\n");
    let mut state = serde_json::to_value(&cutter).expect("JSON");
    serde_json::from_value::<Cutter>(state.clone()).expect("a cutter");
    state["safe"]["sentence"] = json!(1);
    let error = serde_json::from_value::<Cutter>(state).unwrap_err();
    assert!(error.to_string().contains("damaged"), "{error}");
}

#[test]
fn a_damaged_answer_gives_an_error_or_goes_on() {
    let mut cutter = Cutter::new(rules());
    let mut answer = Answer::new();
    answer.apply(cutter.push("# One\n\nTwo\n\nThree"));
    answer.apply(cutter.flush());
    let state = serde_json::to_value(&answer).expect("JSON");
    let mut refused = 0;
    for state in damaged(&state) {
        let Ok(mut answer) = serde_json::from_value::<Answer>(state) else {
            refused += 1;
            continue;
        };
        let mut cutter = Cutter::starting_at(rules(), answer.next_block());
        answer.apply(cutter.push("Four\n\nFive"));
        answer.apply(cutter.finish(End::Complete));
        let _ = answer.changes_since(0);
        let _ = answer.state();
    }
    assert!(refused > 0);
}
