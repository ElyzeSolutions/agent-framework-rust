use agent_framework_durable::AgentSessionId;
use agent_framework_testkit::Logs;
use serde_json::{Value, json};

use crate::host::{Echo, Host, outcome};

const PRIVATE: &str = "private-text-of-a-caller";
const OPERATIONS: [&str; 4] = ["run", "reset", "expire_responses", "delete"];

/// States that the check refuses, each with a private text at the wrong place.
fn wrong_states() -> Vec<Value> {
    let state = |data: Value| json!({"schemaVersion": "2.0.0", "data": data});
    vec![
        state(json!({"conversationHistory": PRIVATE})),
        state(json!({
            "conversationHistory": [{"$type": PRIVATE}],
            "terminalResults": {}, "completionReceipts": {},
        })),
        state(json!({
            "conversationHistory": [], "terminalResults": {},
            "completionReceipts": {"turn": {"correlationId": "turn", "outcome": PRIVATE}},
        })),
    ]
}

/// What the scheduler keeps of a failure, and what the log says about it, has no text of a caller.
#[tokio::test]
async fn test_operation_validation_failures_omit_input() {
    let entity = AgentSessionId::new("privacy", "session").entity().unwrap();
    for operation in OPERATIONS {
        for state in wrong_states() {
            let logs = Logs::start();
            let host = Host::of(Echo::named("privacy"));
            let request = json!({"message": "go", "correlationId": "request"});
            let state = state.to_string();

            let batch = host
                .operation(&entity, operation, Some(&request), Some(&state))
                .await;

            assert!(outcome(&batch).is_err(), "{operation}: {state}");
            assert_eq!(batch.entity_state.as_deref(), Some(state.as_str()));
            assert!(
                !format!("{:?}", batch.results).contains(PRIVATE),
                "{operation}: {state}"
            );
            assert!(
                !logs.texts().join("\n").contains(PRIVATE),
                "{operation}: {state}"
            );
        }
    }
}

/// The input of a turn is private in each form of a mistake, also when it is no JSON object at all.
#[tokio::test]
async fn test_run_phase_validation_failures_omit_input() {
    let entity = AgentSessionId::new("privacy", "session").entity().unwrap();
    for request in [
        json!(PRIVATE),
        json!([PRIVATE]),
        json!({"message": "go", "correlationId": {"id": PRIVATE}}),
    ] {
        let logs = Logs::start();
        let host = Host::of(Echo::named("privacy"));

        let batch = host.operation(&entity, "run", Some(&request), None).await;

        assert!(outcome(&batch).is_err(), "{request}");
        assert!(
            !format!("{:?}", batch.results).contains(PRIVATE),
            "{request}"
        );
        assert!(!logs.texts().join("\n").contains(PRIVATE), "{request}");
    }
}

/// An error that no text of a caller is in keeps its words, so that somebody can find the reason.
#[tokio::test]
async fn test_operation_ordinary_failures_keep_their_details() {
    let entity = AgentSessionId::new("privacy", "session").entity().unwrap();
    let state = json!({"schemaVersion": "3.0.0", "data": {}}).to_string();
    for operation in OPERATIONS {
        let host = Host::of(Echo::named("privacy"));
        let request = json!({"message": "go", "correlationId": "request"});

        let batch = host
            .operation(&entity, operation, Some(&request), Some(&state))
            .await;

        let (_, text) = outcome(&batch).unwrap_err();
        assert!(text.contains("schemaVersion"), "{text}");
    }
}
