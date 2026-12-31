//! A person confirms or declines a change of the state.

use agent_framework_ag_ui::{AgUiAgent, AgUiOptions, PredictState};
use agent_framework_testkit::FakeClient;

use crate::support::*;

/// The text that answers this result of the screen, in small letters.
async fn answer(agent: &AgUiAgent, call_id: &str, result: &Value) -> String {
    let message = json!({"role": "tool", "content": dumps(result), "toolCallId": call_id});
    let input = json!({"messages": [message], "state": {"document": "Updated content"}});
    let texts = of_type(&play(agent, &input).await, "TEXT_MESSAGE_CONTENT");
    assert_ne!(texts, json!([]));
    let texts: String = items(&texts).map(|event| text(&event["delta"])).collect();
    texts.to_lowercase()
}

fn plain() -> AgUiAgent {
    screen(&FakeClient::new([says("OK")]), NO_TOOLS)
}

#[tokio::test]
async fn test_tool_result_confirm_changes_accepted() {
    let options = AgUiOptions::new()
        .state_field("document", json!({"type": "string"}))
        .predict(PredictState::new("document", "write_doc", "content"));
    let agent = screen_with(
        &FakeClient::new([says("Document updated")]),
        NO_TOOLS,
        options,
    );
    let said = answer(
        &agent,
        "confirm_call_123",
        &json!({"accepted": true, "steps": []}),
    )
    .await;

    assert!(
        said.contains("changes") || said.contains("document"),
        "{said}"
    );
}

#[tokio::test]
async fn test_tool_result_confirm_changes_rejected() {
    let no = json!({"accepted": false, "steps": []});
    let said = answer(&plain(), "confirm_call_123", &no).await;

    assert!(said.contains("what would you like me to change"), "{said}");
}

#[tokio::test]
async fn test_tool_result_function_approval_accepted() {
    let yes = json!({
        "accepted": true,
        "steps": [
            {"id": "step1", "description": "Send email", "status": "enabled"},
            {"id": "step2", "description": "Create calendar event", "status": "enabled"},
        ],
    });
    let said = answer(&plain(), "approval_call_123", &yes).await;

    for part in [
        "executing",
        "2 approved steps",
        "send email",
        "create calendar event",
    ] {
        assert!(said.contains(part), "{said}");
    }
}

#[tokio::test]
async fn test_tool_result_function_approval_rejected() {
    let no = json!({
        "accepted": false,
        "steps": [{"id": "step1", "description": "Send email", "status": "disabled"}],
    });
    let said = answer(&plain(), "approval_call_123", &no).await;

    assert!(
        said.contains("what would you like me to change about the plan"),
        "{said}"
    );
}
