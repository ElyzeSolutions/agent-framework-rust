//! Tools that change the state with their result.

use agent_framework_ag_ui::{AgUiOptions, PredictState};

use crate::support::*;

async fn weather_with(contents: &[Value], fields: &[(&str, &str)], state: Value) -> Value {
    let mut all = vec![("weather", "object")];
    all.extend(fields);
    weather_as(contents, with_fields(&all), state).await
}

async fn weather_as(contents: &[Value], options: AgUiOptions, state: Value) -> Value {
    let messages = &user("What's the weather in SF?")["messages"];
    let mut input = in_run("thread-det-state", "run-det-state", messages);
    input["state"] = state;
    let events = play_stub(contents, options, &input).await;
    sound(&events);
    events
}

async fn weather(contents: &[Value]) -> Value {
    weather_with(contents, &[], json!({"weather": {}})).await
}

fn asked(call_id: &str) -> Value {
    called("get_weather", call_id, r#"{"city": "SF"}"#)
}

fn changed(call_id: &str, text: &str, state: &Value) -> Value {
    gave(call_id, json!([state_update(text, state)]))
}

const FOGGY: &str = "Weather in SF: 14°C foggy";

fn foggy() -> Value {
    json!({"city": "SF", "temp": 14, "conditions": "foggy"})
}

#[tokio::test]
async fn test_deterministic_state_emits_snapshot_after_tool_result() {
    let events = weather(&[
        asked("call-1"),
        changed("call-1", FOGGY, &json!({"weather": foggy()})),
        said("It's 14°C and foggy in SF."),
    ])
    .await;
    let expected = [
        "RUN_STARTED",
        "TOOL_CALL_START",
        "TOOL_CALL_ARGS",
        "TOOL_CALL_END",
        "TOOL_CALL_RESULT",
        "STATE_SNAPSHOT",
        "RUN_FINISHED",
    ];
    in_order(&events, &expected);
    assert_eq!(state_in(&events)["weather"], foggy());
}

#[tokio::test]
async fn test_deterministic_state_does_not_fire_for_plain_tool_result() {
    let events = weather(&[
        asked("call-1"),
        gave("call-1", "14°C foggy"),
        said("It's 14°C and foggy."),
    ])
    .await;
    // Only the state at the start.
    assert_eq!(len(&of_type(&events, "STATE_SNAPSHOT")), 1);
}

#[tokio::test]
async fn test_deterministic_state_merges_into_initial_state() {
    let new = json!({"weather": {"city": "SF", "temp": 14}});
    let events = weather_with(
        &[asked("call-1"), changed("call-1", "Weather: 14°C", &new)],
        &[("user_preferences", "object")],
        json!({"weather": {}, "user_preferences": {"unit": "C"}}),
    )
    .await;
    let expected =
        json!({"weather": {"city": "SF", "temp": 14}, "user_preferences": {"unit": "C"}});
    assert_eq!(state_in(&events), expected);
}

#[tokio::test]
async fn test_deterministic_state_llm_visible_text_is_clean() {
    let new = json!({"weather": {"city": "SF", "temp": 14}});
    let events = weather(&[asked("call-1"), changed("call-1", FOGGY, &new)]).await;
    assert_eq!(first(&events, "TOOL_CALL_RESULT")["content"], FOGGY);
}

#[tokio::test]
async fn test_deterministic_state_multiple_tools_merge_in_order() {
    let new = json!({"weather": {"city": "SF", "temp": 14}, "source": "primary"});
    let contents = [
        asked("call-a"),
        changed("call-a", "First result", &new),
        called("get_weather_refined", "call-b", r#"{"city": "SF"}"#),
        changed("call-b", "Refined result", &json!({"source": "refined"})),
        said("Here you go."),
    ];
    let start = json!({"weather": {}});
    let events = weather_with(&contents, &[("source", "string")], start).await;
    assert!(len(&of_type(&events, "STATE_SNAPSHOT")) >= 2);
    let last = state_in(&events);
    assert_eq!(last["weather"], json!({"city": "SF", "temp": 14}));
    assert_eq!(last["source"], "refined");
}

#[tokio::test]
async fn test_deterministic_state_coexists_with_predict_state_config() {
    let contents = [
        called("write_draft", "call-1", r#"{"body": "Hello world"}"#),
        changed(
            "call-1",
            "Draft saved",
            &json!({"weather": {"city": "SF", "temp": 14}}),
        ),
    ];
    let options = with_fields(&[("weather", "object"), ("draft", "string")])
        .predict(PredictState::new("draft", "write_draft", "body"))
        .confirm(false);
    let start = json!({"weather": {}, "draft": ""});
    let events = weather_as(&contents, options, start).await;
    let expected = json!({"weather": {"city": "SF", "temp": 14}, "draft": "Hello world"});
    assert_eq!(state_in(&events), expected);
}

#[tokio::test]
async fn test_tool_result_display_payload_reaches_ui_event_only() {
    let shown = gave("call-1", json!([shown_result(FOGGY, foggy())]));
    let events = weather(&[asked("call-1"), shown]).await;
    let content = &first(&events, "TOOL_CALL_RESULT")["content"];
    assert_eq!(loads(content), foggy());
}

#[tokio::test]
async fn test_tool_result_display_falls_back_to_text_when_unset() {
    let new = json!({"weather": {"city": "SF", "temp": 14}});
    let events = weather(&[asked("call-1"), changed("call-1", FOGGY, &new)]).await;
    let result = first(&events, "TOOL_CALL_RESULT");
    assert_eq!(result["content"], FOGGY);
    assert!(!has(result.to_string(), "__ag_ui_tool_result"));
}

#[tokio::test]
async fn test_tool_result_display_coexists_with_state_snapshot() {
    let update = agent_framework_ag_ui::state_update(FOGGY)
        .show(foggy())
        .state(object(&json!({"weather": foggy()})));
    let result: Value = update.into_content().to_json().into();
    let events = weather(&[asked("call-1"), gave("call-1", json!([result]))]).await;
    let expected = ["TOOL_CALL_RESULT", "STATE_SNAPSHOT", "RUN_FINISHED"];
    in_order(&events, &expected);
    let content = &first(&events, "TOOL_CALL_RESULT")["content"];
    assert_eq!(loads(content), foggy());

    let after = items(&events).skip_while(|event| event["type"] != "TOOL_CALL_RESULT");
    let after: Value = after.cloned().collect();
    let states = of_type(&after, "STATE_SNAPSHOT");
    assert_eq!(len(&states), 1);
    assert_eq!(states[0]["snapshot"], json!({"weather": foggy()}));
}
