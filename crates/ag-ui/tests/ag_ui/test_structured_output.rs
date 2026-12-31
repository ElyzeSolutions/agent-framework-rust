//! An answer that is a JSON object: a text, and the state.

use agent_framework_ag_ui::AgUiOptions;
use agent_framework_testkit::FakeClient;

use crate::support::*;

async fn answer(answer: &str, options: AgUiOptions) -> Value {
    let agent = screen_with(&FakeClient::new([says(answer)]), NO_TOOLS, options);
    play(&agent, &user("Go")).await
}

fn structured(fields: &[(&str, &str)]) -> AgUiOptions {
    with_fields(fields).structured_answer(true)
}

fn texts(events: &Value) -> Value {
    each(&of_type(events, "TEXT_MESSAGE_CONTENT"), "delta")
}

#[tokio::test]
async fn test_structured_output_with_recipe() {
    let answered = r#"{"recipe": {"name": "Pasta"}, "message": "Here is your recipe"}"#;
    let events = answer(answered, structured(&[("recipe", "object")])).await;
    assert_eq!(state_in(&events), json!({"recipe": {"name": "Pasta"}}));
    assert_eq!(texts(&events), json!(["Here is your recipe"]));
}

#[tokio::test]
async fn test_structured_output_with_steps() {
    let steps = json!([
        {"id": "1", "description": "Step 1", "status": "pending"},
        {"id": "2", "description": "Step 2", "status": "pending"},
    ]);
    let answered = json!({"steps": steps}).to_string();
    let events = answer(&answered, structured(&[("steps", "array")])).await;
    assert_eq!(state_in(&events), json!({"steps": steps}));
}

#[tokio::test]
async fn test_structured_output_with_no_schema_match() {
    let answered = r#"{"data": {"key": "value"}}"#;
    let events = answer(answered, structured(&[("result", "object")])).await;
    // Only the state at the start.
    let states = each(&of_type(&events, "STATE_SNAPSHOT"), "snapshot");
    assert_eq!(states, json!([{"result": {}}]));
}

#[tokio::test]
async fn test_structured_output_without_schema() {
    let answered = r#"{"data": {"key": "value"}, "info": "processed"}"#;
    let events = answer(answered, structured(&[])).await;
    let state = &first(&events, "STATE_SNAPSHOT")["snapshot"];
    assert_eq!(
        *state,
        json!({"data": {"key": "value"}, "info": "processed"})
    );
}

#[tokio::test]
async fn test_no_structured_output_when_no_response_format() {
    let events = answer("Regular text", AgUiOptions::new()).await;
    assert_eq!(texts(&events), json!(["Regular text"]));
}

#[tokio::test]
async fn test_structured_output_with_message_field() {
    let answered = r#"{"recipe": {"name": "Salad"}, "message": "Fresh salad recipe ready"}"#;
    let events = answer(answered, structured(&[("recipe", "object")])).await;
    assert_eq!(texts(&events), json!(["Fresh salad recipe ready"]));
    texts_balanced(&events);
    has_type(&events, "TEXT_MESSAGE_START");
}

#[tokio::test]
async fn test_empty_updates_no_structured_processing() {
    let client = FakeClient::new([reply(&[])]);
    let agent = screen_with(&client, NO_TOOLS, structured(&[]));
    let events = play(&agent, &user("Test")).await;
    exactly(&events, &["RUN_STARTED", "RUN_FINISHED"]);
}

/// A program that wants JSON as text does not switch the structured answer on.
#[tokio::test]
async fn test_structured_output_with_json_schema_mapping_emits_text() {
    let answered = r#"{"name": "Alice", "age": 30}"#;
    let events = answer(answered, AgUiOptions::new()).await;
    assert_eq!(texts(&events), json!([answered]));
}
