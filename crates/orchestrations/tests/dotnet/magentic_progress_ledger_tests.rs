//! `MagenticProgressLedgerTests.cs`

use agent_framework_orchestrations::MagenticProgressLedger;
use serde_json::{Value, json};

use crate::common::streamed;
use crate::magentic::{replay, satisfied, team};

fn full() -> Value {
    json!({
        "is_request_satisfied": {"answer": false},
        "is_in_loop": {"answer": false},
        "is_progress_being_made": {"answer": true},
        "instruction_or_question": {"answer": "go"},
        "next_speaker": {"answer": "CodeExecutor"},
    })
}

fn read(value: &Value) -> Result<MagenticProgressLedger, String> {
    MagenticProgressLedger::read(&value.to_string()).map_err(|error| error.message().to_owned())
}

#[test]
fn next_speaker_slot_ignores_missing_or_malformed_reasons() {
    let speakers = [
        (json!({}), None),
        (json!(null), None),
        (json!({"answer": "CodeExecutor"}), Some("CodeExecutor")),
        (
            json!({"answer": "CodeExecutor", "reason": null}),
            Some("CodeExecutor"),
        ),
        (
            json!({"answer": "CodeExecutor", "reason": 42}),
            Some("CodeExecutor"),
        ),
    ];
    for (speaker, expected) in speakers {
        let mut value = full();
        value["next_speaker"] = speaker;
        match (read(&value), expected) {
            (Ok(ledger), Some(name)) => {
                assert_eq!(ledger.next_speaker.answer, name);
                assert_eq!(ledger.next_speaker.reason, "");
            }
            (Err(error), None) => assert!(error.contains("next_speaker"), "{error}"),
            other => panic!("{value}: {other:?}"),
        }
    }
}

#[test]
fn test_extract_json_fails_when_unbalanced() {
    let text =
        "Some text before the JSON embed.\n{\"key\": { \"key2\": \"value\" }\nSome text after.";
    let error = MagenticProgressLedger::read(text).unwrap_err();
    assert_eq!(error.message(), "Unbalanced JSON braces.");
}

#[test]
fn test_extract_json_fails_when_no_json() {
    let error = MagenticProgressLedger::read("Some text, without JSON").unwrap_err();
    assert_eq!(error.message(), "No JSON object found.");
}

#[test]
fn test_progress_ledger_state_fails_to_update_when_required_answers_missing() {
    assert!(read(&full()).is_ok());
    for key in full().as_object().unwrap().keys() {
        for wrong in [
            Value::Null,
            json!({}),
            json!({"answer": null}),
            json!({"answer": 42}),
        ] {
            let mut value = full();
            value[key] = wrong;
            let error = read(&value).unwrap_err();
            assert!(error.contains(key), "{error}");
        }
    }
}

#[tokio::test]
async fn test_progress_ledger_state_generates_correct_schema() {
    let manager = replay(["Facts", "Plan", &satisfied(), "End"]);
    streamed(team(&manager).build().unwrap().run("Task".to_owned())).await;
    let prompt = manager.inputs()[2].last().unwrap().clone();
    for part in [
        "Is the request fully satisfied?",
        "Are we in a loop",
        "Are we making forward progress?",
        "Who should speak next? (select from: Worker)",
        "What instruction or question",
        "\"is_request_satisfied\": {",
        "\"is_in_loop\": {",
        "\"is_progress_being_made\": {",
        "\"answer\": boolean",
        "\"next_speaker\": {",
        "\"answer\": string (select from: Worker)",
        "\"instruction_or_question\": {",
    ] {
        assert!(prompt.contains(part), "{part} is not in {prompt}");
    }
}
