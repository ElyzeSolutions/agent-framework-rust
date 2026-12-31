//! Answers when a store keeps the conversation.

use agent_framework_ag_ui::MemorySnapshots;
use agent_framework_core::types::{Error, ErrorKind};

use super::*;

fn other() -> Value {
    json!({"id": "other-input", "reason": "input_required", "message": "Choose another value."})
}

async fn stored(store: &MemorySnapshots) -> Value {
    kept(store, "tenant-a", "thread-weather").await
}

fn lost() -> Reply {
    Error::new(
        ErrorKind::ResponseInvalidated,
        "provider continuation failed",
    )
    .into()
}

#[tokio::test]
async fn test_agent_endpoint_approval_resume_seeds_provider_history_from_snapshot() {
    let weather = weather_in(MemorySnapshots::new(), says("Done.")).await;
    weather.talk.resume(&[agree(WEATHER)]).await;
    assert_eq!(weather.ran.all(), ["get_weather:Seattle"]);
    let messages = model_messages(&weather.client);
    let received = items(&messages).flat_map(|message| {
        let contents = items(&message["contents"]);
        contents.map(|it| json!([message["role"], it["type"], it["call_id"], it["name"]]))
    });
    let received: Value = received.collect();
    assert_eq!(
        received,
        json!([
            ["user", "text", null, null],
            ["assistant", "function_call", WEATHER, "get_weather"],
            ["tool", "function_result", WEATHER, null],
        ])
    );
}

#[tokio::test]
async fn test_agent_endpoint_approved_result_is_persisted_before_provider_continuation_failure() {
    let store = FailNext::default();
    let weather = weather_in(store.clone(), lost()).await;
    let events = weather.talk.resume(&[agree(WEATHER)]).await;
    assert_eq!(weather.ran.all(), ["get_weather:Seattle"]);
    assert_eq!(results_in(&events), json!([[WEATHER, "Sunny in Seattle"]]));
    assert_eq!(codes(&events), json!(["ResponseInvalidated"]));
    let snapshot = stored(&store.store).await;
    assert!(!is_filled(&snapshot["interrupt"]));
    assert!(
        snapshot["messages"]
            .to_string()
            .contains("Sunny in Seattle")
    );
}

#[tokio::test]
async fn test_agent_endpoint_rejected_approval_is_persisted_before_provider_continuation_failure() {
    let store = FailNext::default();
    let weather = weather_in(store.clone(), lost()).await;
    let events = weather.talk.resume(&[disagree(WEATHER)]).await;
    assert_eq!(weather.ran.all(), [""; 0]);
    assert_eq!(codes(&events), json!(["ResponseInvalidated"]));
    let snapshot = stored(&store.store).await;
    assert!(!is_filled(&snapshot["interrupt"]));
    let refused = "Tool call invocation was rejected by user";
    assert!(snapshot["messages"].to_string().contains(refused));
}

#[tokio::test]
async fn test_agent_endpoint_approval_resume_preserves_other_stored_interrupts() {
    let store = FailNext::default();
    let weather = weather_in(store.clone(), says("Done.")).await;
    let mut snapshot = stored(&store.store).await;
    push(&mut snapshot["interrupt"], other());
    keep(&store, "tenant-a", "thread-weather", &snapshot).await;
    weather.talk.resume(&[agree(WEATHER)]).await;
    assert_eq!(weather.ran.all(), ["get_weather:Seattle"]);
    let snapshot = stored(&store.store).await;
    assert_eq!(snapshot["interrupt"], json!([other()]));
}

#[tokio::test]
async fn test_agent_endpoint_cancelled_approval_resume_clears_persisted_interrupt() {
    let ran = Ran::new();
    let client = FakeClient::new([reply(&[json!([weather_call()])])]);
    let options = AgUiOptions::new().snapshots(MemorySnapshots::new());
    let agent = screen_with(&client, weather_tool(&ran), options);
    let talk = Talk::scoped(agent.clone(), "agent-approval-thread");
    let questions = talk.ask("What is the weather?").await;
    assert_eq!(questions[0]["id"], WEATHER);

    let events = talk.resume(&[cancel(WEATHER)]).await;
    assert_eq!(last(&events)["type"], "RUN_FINISHED");
    no_error(&events);
    assert_eq!(ran.all(), [""; 0]);
    let place = at("tenant-a/agent-approval-thread");
    let waiting = agent.approvals().waiting(&place, false);
    assert_eq!(waiting, Vec::<String>::new());
    is_over(&talk.look().await);
}

#[tokio::test]
async fn test_agent_endpoint_stale_approval_snapshot_cannot_recreate_missing_authority() {
    let store = FailNext::default();
    let first = weather_in(store.clone(), says("Done.")).await;
    // Another process has the store, but not the approvals.
    let options = AgUiOptions::new().snapshots(store);
    let restarted = AgUiAgent::with_options(first.agent.clone(), options);
    let restarted = Talk::scoped(restarted, "thread-weather");
    let events = restarted.resume(&[agree(WEATHER)]).await;
    assert_eq!(codes(&events), json!(["APPROVAL_RESUME_NOT_FOUND"]));
    assert_eq!(first.ran.all(), [""; 0]);
    is_over(&restarted.look().await);
}

#[tokio::test]
async fn test_agent_endpoint_approval_snapshot_save_failure_does_not_duplicate_execution() {
    let store = FailNext::default();
    let weather = weather_in(store.clone(), says("Done.")).await;
    store.fail_next_save();
    weather.talk.resume(&[agree(WEATHER)]).await;
    let events = weather.talk.resume(&[agree(WEATHER)]).await;
    assert_eq!(weather.ran.all(), ["get_weather:Seattle"]);
    no_error(&events);
    assert_eq!(results_in(&events), json!([[WEATHER, "Sunny in Seattle"]]));
    is_over(&weather.talk.look().await);
}
