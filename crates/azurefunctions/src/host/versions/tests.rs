use agent_framework_durable::durabletask::wire::{OrchestratorAction, ScheduleTaskAction};
use serde_json::{Value, json};

use super::*;

fn marked(version: &str, input: Option<&str>) -> Option<String> {
    let step = ScheduleTaskAction {
        name: "step".to_owned(),
        version: (!version.is_empty()).then(|| version.to_owned()),
        input: input.map(str::to_owned),
        ..ScheduleTaskAction::default()
    };
    let mut answer = OrchestratorResponse {
        actions: vec![OrchestratorAction {
            orchestrator_action_type: Some(OrchestratorActionType::ScheduleTask(step)),
            ..OrchestratorAction::default()
        }],
        ..OrchestratorResponse::default()
    };
    mark(&mut answer);
    match answer.actions.remove(0).orchestrator_action_type {
        Some(OrchestratorActionType::ScheduleTask(step)) => step.input,
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_version_and_the_exact_input_come_back() {
    for version in ["1", "2 \"b\""] {
        for input in [
            None,
            Some(""),
            Some("null"),
            Some(r#"{"b": 1.10, "a":"\u00e9"}"#),
        ] {
            let found = unmark(marked(version, input).unwrap());
            assert_eq!(found.version, version);
            assert_eq!(found.input.as_deref(), input);
        }
    }
}

#[test]
fn a_step_without_a_version_keeps_its_input() {
    for input in [
        None,
        Some("null"),
        Some("\"text\""),
        Some(r#"{"input":"x"}"#),
    ] {
        assert_eq!(marked("", input).as_deref(), input);
    }
}

/// The text of a caller can be the whole input of a step, and a host can send it without the quotes.
#[test]
fn a_caller_cannot_choose_the_version() {
    let wrong = json!({"$version": "9", "input": "1"});
    let quoted = Value::String(wrong.to_string());
    let twice = Value::String(quoted.to_string());
    for input in [wrong, quoted, twice] {
        let input = input.to_string();
        for version in ["", "1"] {
            let found = unmark(marked(version, Some(&input)).unwrap());
            assert_eq!(found.version, version);
            assert_eq!(found.input.as_deref(), Some(input.as_str()));
        }
    }
}
