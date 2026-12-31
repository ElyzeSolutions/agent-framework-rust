//! An answer that waits for an approval, on its way through the state to an orchestration.

use agent_framework_core::types::ContentKind;
use serde_json::{Value, json};

use crate::state::{finished, noon, read};
use crate::test_executors::one_call::{ask, response, typed};

fn pending() -> Value {
    json!({"messages": [{"role": "assistant", "contents": [{
        "$type": "unknown",
        "content": {
            "type": "function_approval_request", "id": "approval", "user_input_request": true,
            "function_call": {
                "type": "function_call", "call_id": "call", "name": "never_invoked",
                "arguments": {"type": "business", "n": false},
            },
        },
        "pythonContentEncoding": {"profile": "agent-framework-python.content", "version": 1},
    }]}]})
}

/// The answer as the entity gives it back.
fn delivered() -> Value {
    let mut raw = finished("succeeded", false, false);
    raw["data"]["terminalResults"]["c"]["response"] = pending();
    json!(read(&raw).response("c", noon()).unwrap().unwrap())
}

#[tokio::test]
async fn test_shared_approval_direct_and_json_task_delivery_agree() {
    // The caller wants an object. The question comes first, and it is no wrong answer.
    let played = ask(typed(), Ok(delivered())).await;
    assert_eq!(played.output()["value"], json!(null));
    let answer = response(&played);
    let questions: Vec<_> = answer.user_input_requests().collect();
    assert_eq!(questions.len(), 1);
    let ContentKind::ApprovalRequest(question) = &questions[0].kind else {
        panic!("this is a question for an approval");
    };
    assert_eq!(question.id, "approval");
    let call = &json!(questions[0])["function_call"];
    assert_eq!(call["call_id"], "call");
    assert_eq!(call["name"], "never_invoked");
    assert_eq!(call["arguments"], json!({"type": "business", "n": false}));
}

#[tokio::test]
async fn test_shared_values_with_approval_content_keep_presence_and_json_type_fidelity() {
    for value in [
        json!({"answer": 1}),
        json!({"answer": "1"}),
        json!(false),
        json!(0),
    ] {
        let mut raw = delivered();
        raw["value"] = value.clone();
        let played = ask(typed(), Ok(raw)).await;
        assert_eq!(played.output()["value"], value);
        assert_eq!(response(&played).user_input_requests().count(), 1);
    }
}
