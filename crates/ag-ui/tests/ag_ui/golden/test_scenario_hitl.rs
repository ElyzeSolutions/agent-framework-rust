//! A person confirms what the model writes.

use agent_framework_ag_ui::{AgUiOptions, PredictState};

use crate::support::*;

fn options() -> AgUiOptions {
    AgUiOptions::new()
        .state_field(
            "tasks",
            json!({"type": "array", "items": {"type": "object"}}),
        )
        .predict(PredictState::new("tasks", "generate_task_steps", "steps"))
}

fn steps() -> Value {
    json!([
        {"description": "Step 1: Plan", "status": "enabled"},
        {"description": "Step 2: Execute", "status": "enabled"},
    ])
}

async fn first_turn() -> Value {
    let mut input = in_run(
        "thread-hitl",
        "run-hitl",
        &user("Plan my tasks")["messages"],
    );
    input["state"] = json!({"tasks": []});
    let arguments = dumps(&json!({"steps": steps()}));
    let contents = [called("generate_task_steps", "call-steps", arguments)];
    play_stub(&contents, options(), &input).await
}

#[tokio::test]
async fn test_hitl_turn1_golden_sequence() {
    let events = first_turn().await;
    bookends(&events);
    no_error(&events);
    let names = each(&of_type(&events, "TOOL_CALL_START"), "toolCallName");
    assert!(has(&names, "generate_task_steps"));
    assert!(has(&names, "confirm_changes"));
    assert!(len(&interrupts_in(&events)) > 0);
}

#[tokio::test]
async fn test_hitl_turn1_tool_calls_balanced() {
    calls_balanced(&first_turn().await);
}

#[tokio::test]
async fn test_hitl_turn1_text_messages_balanced() {
    texts_balanced(&first_turn().await);
}

#[tokio::test]
async fn test_hitl_turn2_resume_with_approval() {
    let function =
        json!({"name": "confirm_changes", "arguments": dumps(&json!({"steps": steps()}))});
    let answer = dumps(&json!({"accepted": true, "steps": steps()}));
    let messages = json!([
        {"role": "user", "content": "Plan my tasks"},
        {"role": "assistant", "tool_calls": [{"id": "confirm-id-1", "type": "function", "function": function}]},
        {"role": "tool", "toolCallId": "confirm-id-1", "content": answer},
    ]);
    let mut input = in_run("thread-hitl", "run-hitl-2", &messages);
    input["state"] = json!({"tasks": []});
    let events = play_stub(&[said("Tasks confirmed!")], options(), &input).await;
    sound(&events);
    has_type(&events, "TEXT_MESSAGE_CONTENT");
    is_over(&events);
}
