//! An agent whose answer is the state.

use agent_framework_ag_ui::AgUiOptions;

use crate::support::*;

async fn recipe(answer: &Value) -> Value {
    let options = AgUiOptions::new()
        .state_field("recipe_title", json!({"type": "string"}))
        .state_field(
            "ingredients",
            json!({"type": "array", "items": {"type": "string"}}),
        )
        .structured_answer(true);
    let messages = &user("Give me a pasta recipe")["messages"];
    let mut input = in_run("thread-state", "run-state", messages);
    input["state"] = json!({"recipe_title": "", "ingredients": []});
    play_stub(&[said(&answer.to_string())], options, &input).await
}

#[tokio::test]
async fn test_shared_state_emits_state_snapshot() {
    let events = recipe(&json!({
        "recipe_title": "Pasta Carbonara",
        "ingredients": ["pasta", "eggs", "cheese"],
        "message": "Here is your recipe!",
    }))
    .await;
    bookends(&events);
    no_error(&events);
    let expected =
        json!({"recipe_title": "Pasta Carbonara", "ingredients": ["pasta", "eggs", "cheese"]});
    assert_eq!(state_in(&events), expected);
}

#[tokio::test]
async fn test_shared_state_initial_snapshot_on_first_update() {
    let answer = json!({"recipe_title": "Test", "ingredients": [], "message": "hi"});
    in_order(&recipe(&answer).await, &["RUN_STARTED", "STATE_SNAPSHOT"]);
}

#[tokio::test]
async fn test_shared_state_text_emitted_from_message_field() {
    let answer =
        json!({"recipe_title": "Pasta", "ingredients": ["pasta"], "message": "Enjoy your pasta!"});
    let texts = of_type(&recipe(&answer).await, "TEXT_MESSAGE_CONTENT");
    let whole: String = items(&texts).map(|event| text(&event["delta"])).collect();
    assert_eq!(whole, "Enjoy your pasta!");
}
