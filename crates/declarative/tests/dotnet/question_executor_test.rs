//! When a question is asked, asked again, and what its answer leaves.

use serde_json::{Value as Json, json};

use crate::support::flow::{Flow, Ran, after, say};

/// A question for `Local.TestVariable` with more fields.
fn question(fields: &Json) -> Json {
    let mut question = json!({
        "kind": "Question",
        "id": "ask",
        "prompt": "Please provide a value",
        "variable": "Local.TestVariable",
    });
    let all = question.as_object_mut().unwrap();
    all.extend(fields.as_object().unwrap().clone());
    question
}

/// Starts a workflow with this question. True: it asks.
async fn asks(value: Json, fields: Json) -> bool {
    let actions = after(
        json!({"Local.TestVariable": value}),
        json!([question(&fields)]),
    );
    let ran = Flow::of(actions).run(json!({})).await;
    let is_asked = !ran.questions().is_empty();
    assert_eq!(ran.get("Local.TestVariable"), &value);
    is_asked
}

/// Answers a question one time.
async fn answered(fields: Json, answer: &str) -> Ran {
    let flow = Flow::of(json!([question(&fields)]));
    let asked = flow.run(json!({})).await;
    flow.answer(&asked.questions()[0].request_id, say(answer))
        .await
}

#[tokio::test]
async fn question_execute_with_result_undefined_async() {
    assert!(asks(Json::Null, json!({"alwaysPrompt": false})).await);
}

#[tokio::test]
async fn question_execute_with_always_prompt_async() {
    assert!(asks(json!("existing-value"), json!({"alwaysPrompt": true})).await);
}

#[tokio::test]
async fn question_execute_with_skip_mode_async_with_result_undefined_async() {
    for mode in [
        "AlwaysSkipIfVariableHasValue",
        "SkipOnFirstExecutionIfVariableHasValue",
        "AlwaysAsk",
    ] {
        assert!(
            asks(Json::Null, json!({"skipQuestionMode": mode})).await,
            "{mode}"
        );
    }
}

#[tokio::test]
async fn question_execute_with_skip_mode_async_with_result_defined_async() {
    for (mode, is_asked) in [
        ("AlwaysSkipIfVariableHasValue", false),
        ("SkipOnFirstExecutionIfVariableHasValue", false),
        ("AlwaysAsk", true),
        ("=If(true, \"AlwaysAsk\", \"\")", true),
    ] {
        let fields = json!({"skipQuestionMode": mode});
        assert_eq!(
            asks(json!("existing-value"), fields).await,
            is_asked,
            "{mode}"
        );
    }
}

#[tokio::test]
async fn question_prepare_response_async() {
    let ran = Flow::of(json!([question(&json!({"prompt": "Provide input:"}))]))
        .run(json!({}))
        .await;
    assert_eq!(ran.questions()[0].message, "Provide input:");
}

#[tokio::test]
async fn question_capture_response_with_valid_entity_async() {
    let fields = json!({"entity": "NumberPrebuiltEntity", "alwaysPrompt": true, "autoSend": true});
    let ran = answered(fields, "42").await;
    assert_eq!(ran.get("Local.TestVariable"), &json!(42));
    assert_eq!(ran.get("System.LastMessageText"), &json!("42"));
    assert_eq!(ran.outputs(), [""; 0]);
}

#[tokio::test]
async fn question_capture_response_with_invalid_entity_async() {
    let own = "Invalid input, please try again.";
    for (prompt, shown) in [(Json::Null, "Invalid response"), (json!(own), own)] {
        let fields = json!({"entity": "NumberPrebuiltEntity", "invalidPrompt": prompt, "unrecognizedPrompt": "?"});
        let ran = answered(fields, "not-a-number").await;
        assert_eq!(ran.outputs(), [shown]);
        assert_eq!(ran.questions().len(), 1, "it asks again");
        assert_eq!(ran.get("Local.TestVariable"), &Json::Null);
    }
}

#[tokio::test]
async fn question_capture_response_with_unrecognized_response_async() {
    let own = "Invalid input, please try again.";
    for (prompt, shown) in [(Json::Null, "Invalid response"), (json!(own), own)] {
        let fields = json!({"entity": "StringPrebuiltEntity", "invalidPrompt": "?", "unrecognizedPrompt": prompt});
        let ran = answered(fields, "").await;
        assert_eq!(ran.outputs(), [shown]);
        assert_eq!(ran.questions().len(), 1, "it asks again");
    }
}

#[tokio::test]
async fn question_capture_response_exceeding_repeat_count_async() {
    for default in [json!(0), Json::Null] {
        let fields = json!({
            "entity": "NumberPrebuiltEntity",
            "repeatCount": 0,
            "defaultValue": default,
            "autoSend": true,
        });
        let ran = answered(fields, "not-a-number").await;
        assert_eq!(ran.outputs(), ["Invalid response"]);
        assert_eq!(ran.get("Local.TestVariable"), &default);
        assert_eq!(ran.questions().len(), 0);
        // The person did not give this value, so it is no message of the conversation.
        assert_eq!(ran.get("System.LastMessageText"), &json!(""));
    }
}

/// Without the field .NET sends the answer. Python knows no such field and sends nothing, so only `true` does.
#[tokio::test]
async fn question_capture_response_with_auto_send_false_async() {
    for fields in [json!({"autoSend": false}), json!({})] {
        let ran = answered(fields, "test response").await;
        assert_eq!(ran.get("Local.TestVariable"), &json!("test response"));
        assert_eq!(ran.get("System.LastMessageText"), &json!(""));
        assert_eq!(ran.get("Conversation.messages"), &json!([]));
    }
}

#[tokio::test]
async fn question_capture_response_with_auto_send_true_async() {
    let ran = answered(json!({"autoSend": true}), "test response").await;
    assert_eq!(ran.get("Local.TestVariable"), &json!("test response"));
    assert_eq!(ran.get("System.LastMessageText"), &json!("test response"));
    let messages = ran.get("Conversation.messages");
    assert_eq!(messages[0]["role"], "user");
    assert_eq!(messages[0]["text"], "test response");
}

#[tokio::test]
async fn question_capture_response_with_auto_send_invalid_async() {
    let ran = answered(json!({"autoSend": 33}), "test response").await;
    assert_eq!(ran.get("Local.TestVariable"), &json!("test response"));
    assert_eq!(ran.get("System.LastMessageText"), &json!(""));
}
