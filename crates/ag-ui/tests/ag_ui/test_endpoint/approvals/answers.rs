//! One question, and the answers that fit.

use std::sync::Arc;

use agent_framework_ag_ui::{AgUiAgent, AgUiOptions, MemorySnapshots, SnapshotStore};
use agent_framework_core::types::JsonMap;
use agent_framework_core::{Tool, ToolContext};
use agent_framework_testkit::FakeClient;

use super::*;

fn seattle() -> Value {
    json!([[WEATHER, "Sunny in Seattle"]])
}

fn portland() -> Value {
    json!([[WEATHER, "Sunny in Portland"]])
}

#[tokio::test]
async fn test_endpoint_agent_approval_pause_emits_canonical_interrupt_outcome() {
    let write = call("write_doc", "call_write_doc", json!({"content": "Draft"}));
    let request = json!({"type": "function_approval_request", "id": "call_write_doc", "function_call": write, "user_input_request": true});
    let stub = Stub::new(&json!([{"contents": [request], "role": "assistant"}]));
    let talk = Talk::new(AgUiAgent::new(stub), "thread-approval");
    let questions = talk.ask("Write a draft").await;

    assert_eq!(len(&questions), 1);
    let question = &questions[0];
    assert_eq!(question["id"], "call_write_doc");
    assert_eq!(question["reason"], "tool_call");
    assert_eq!(question["toolCallId"], "call_write_doc");
    assert_eq!(question["message"], "Approve running write_doc?");
    let schema = &question["responseSchema"];
    assert_eq!(
        schema["anyOf"],
        json!([{"required": ["approved"]}, {"required": ["accepted"]}])
    );
    assert_eq!(schema["properties"]["approved"]["type"], "boolean");
    assert_eq!(schema["properties"]["accepted"]["type"], "boolean");
    assert_eq!(schema["properties"]["content"]["type"], "string");
    assert_eq!(
        schema["properties"]["editedArgs"],
        json!({
            "type": "object",
            "description": "Full replacement of the tool arguments. Not merged.",
            "properties": {"content": {"type": "string"}},
            "required": ["content"],
            "additionalProperties": false,
        })
    );
    let metadata = &question["metadata"]["agent_framework"];
    assert_eq!(metadata["type"], "function_approval_request");
    assert_eq!(
        metadata["function_call"],
        json!({"call_id": "call_write_doc", "name": "write_doc", "arguments": {"content": "Draft"}})
    );
}

#[tokio::test]
async fn test_endpoint_agent_approval_resume_entry_executes_approved_tool() {
    let Weather { talk, ran, .. } = weather().await;
    let yes = answer(WEATHER, &json!({"accepted": true}));
    let events = talk.resume(&[yes]).await;
    assert_eq!(results_in(&events), seattle());
    assert_eq!(ran.all(), ["get_weather:Seattle"]);
    is_over(&events);
}

#[tokio::test]
async fn test_endpoint_agent_approval_resume_entry_denial_does_not_execute_tool() {
    let weather = weather().await;
    let tools = vec![weather_tool(&weather.ran)];
    weather.agent.set(without_calls(&weather.client, tools));
    let no = answer(WEATHER, &json!({"accepted": false}));
    let events = weather.talk.resume(&[no]).await;
    assert_eq!(results_in(&events), json!([]));
    assert_eq!(weather.ran.all(), [""; 0]);
    is_over(&events);
}

#[tokio::test]
async fn test_endpoint_agent_approval_resume_entry_applies_edited_arguments() {
    let Weather { talk, ran, .. } = weather().await;
    let yes = answer(WEATHER, &json!({"accepted": true, "city": "Portland"}));
    assert_eq!(results_in(&talk.resume(&[yes]).await), portland());
    assert_eq!(ran.all(), ["get_weather:Portland"]);
}

fn edited() -> Value {
    let payload = json!({"approved": true, "editedArgs": {"city": "Portland"}});
    answer(WEATHER, &payload)
}

#[tokio::test]
async fn test_endpoint_agent_approval_resume_entry_applies_standard_full_replacement_edited_args() {
    let Weather { talk, ran, .. } = weather().await;
    let events = talk.resume(&[edited()]).await;
    no_error(&events);
    assert_eq!(results_in(&events), portland());
    assert_eq!(ran.all(), ["get_weather:Portland"]);
}

#[tokio::test]
async fn test_endpoint_agent_approval_replayed_standard_edited_resume_is_idempotent() {
    let Weather { talk, ran, .. } = weather().await;
    talk.resume(&[edited()]).await;
    let events = talk.resume(&[edited()]).await;
    no_error(&events);
    assert_eq!(results_in(&events), portland());
    assert_eq!(ran.all(), ["get_weather:Portland"]);
}

#[tokio::test]
async fn test_endpoint_agent_approval_replayed_resume_entry_reprojects_retained_result() {
    let Weather { talk, ran, .. } = weather().await;
    talk.resume(&[agree(WEATHER)]).await;
    assert_eq!(ran.all(), ["get_weather:Seattle"]);
    let events = talk.resume(&[agree(WEATHER)]).await;
    assert_eq!(ran.all(), ["get_weather:Seattle"]);
    no_error(&events);
    assert_eq!(results_in(&events), seattle());
}

#[tokio::test]
async fn test_endpoint_agent_approval_cancelled_resume_entry_completes_without_execution() {
    let weather = weather().await;
    let tools = vec![weather_tool(&weather.ran)];
    weather.agent.set(without_calls(&weather.client, tools));
    let events = weather.talk.resume(&[cancel(WEATHER)]).await;
    exactly(&events, &["RUN_STARTED", "RUN_FINISHED"]);
    assert_eq!(weather.ran.all(), [""; 0]);
}

#[tokio::test]
async fn test_endpoint_agent_approval_replayed_cancellation_completes_idempotently() {
    let Weather { talk, ran, .. } = weather().await;
    for _ in 0..2 {
        let events = talk.resume(&[cancel(WEATHER)]).await;
        exactly(&events, &["RUN_STARTED", "RUN_FINISHED"]);
    }
    assert_eq!(ran.all(), [""; 0]);
}

#[tokio::test]
async fn test_endpoint_agent_approval_settlement_failure_prevents_automatic_reexecution() {
    // The tool works, and then its result gets lost.
    let ran = Ran::new();
    let log = ran.clone();
    let run = move |_: JsonMap, _: ToolContext| {
        log.log("Seattle");
        std::future::ready(Err::<String, _>(abort("settlement unavailable")))
    };
    let tool = Tool::with_schema("get_weather", "", json!({"type": "object"}), run);
    let client = FakeClient::new([reply(&[json!([weather_call()])])]);
    let agent = screen(&client, tool.needs_approval());
    let talk = Talk::new(agent, "thread-weather");
    talk.ask("What is the weather?").await;

    let events = talk.resume(&[agree(WEATHER)]).await;
    assert_eq!(ran.all(), ["Seattle"]);
    assert_eq!(len(&codes(&events)), 1);

    let events = talk.resume(&[agree(WEATHER)]).await;
    assert_eq!(ran.all(), ["Seattle"]);
    assert_eq!(codes(&events), json!(["APPROVAL_RESUME_INVALID"]));
    assert!(has(&last(&events)["message"], "indeterminate"));
    assert_eq!(results_in(&events), json!([]));
}

/// The agent has asked if it may record two cities.
async fn cities(thread: &'static str) -> (Talk, Ran, AgUiAgent) {
    let ran = Ran::new();
    let record = ran.guarded("record_city", &["city"], "Recorded");
    let of = |id: &str, city: &str| call_with_id(id, "record_city", id, json!({"city": city}));
    let two = json!([
        of("call_seattle", "Seattle"),
        of("call_portland", "Portland")
    ]);
    let client = FakeClient::new([reply(&[two]), says("Done.")]);
    let options = AgUiOptions::new().snapshots(MemorySnapshots::new());
    let agent = screen_with(&client, record, options);
    let talk = Talk::scoped(agent.clone(), thread);
    let questions = talk.ask("Record two cities").await;
    assert_eq!(
        set(&each(&questions, "id")),
        set(&json!(["call_seattle", "call_portland"]))
    );
    (talk, ran, agent)
}

#[tokio::test]
async fn test_endpoint_agent_approval_resume_omitting_pending_interrupt_emits_run_error() {
    let (talk, ran, _) = cities("thread-two-approvals").await;
    let events = talk.resume(&[agree("call_seattle")]).await;
    assert_eq!(codes(&events), json!(["APPROVAL_RESUME_MISSING_INTERRUPT"]));
    assert_eq!(ran.all(), [""; 0]);
}

#[tokio::test]
async fn test_endpoint_agent_approval_mixed_cancelled_and_resolved_resume_executes_resolved_tool() {
    let (talk, ran, agent) = cities("thread-two-approvals").await;
    let answers = [cancel("call_seattle"), agree("call_portland")];
    let events = talk.resume(&answers).await;
    no_error(&events);
    assert_eq!(
        results_in(&events),
        json!([["call_portland", "Recorded Portland"]])
    );
    assert_eq!(ran.all(), ["record_city:Portland"]);
    let place = at("tenant-a/thread-two-approvals");
    let waiting = agent.approvals().waiting(&place, false);
    assert_eq!(waiting, Vec::<String>::new());

    let events = talk.send(&json!({"messages": []})).await;
    is_over(&events);
}

#[tokio::test]
async fn test_endpoint_agent_approval_resume_with_lost_registry_emits_run_error() {
    let store = Arc::new(MemorySnapshots::new());
    let ran = Ran::new();
    let client = FakeClient::new([reply(&[json!([weather_call()])]), says("Should not run")]);
    let server = || {
        let shared: Arc<dyn SnapshotStore> = Arc::<MemorySnapshots>::clone(&store);
        let options = AgUiOptions::new().shared_snapshots(shared);
        Talk::scoped(
            screen_with(&client, weather_tool(&ran), options),
            "thread-weather",
        )
    };
    let questions = server().ask("What is the weather?").await;
    assert_eq!(each(&questions, "id"), json!([WEATHER]));

    // Another server has the store, but not the approvals.
    let events = server().resume(&[agree(WEATHER)]).await;
    assert_eq!(codes(&events), json!(["APPROVAL_RESUME_NOT_FOUND"]));
    assert_eq!(ran.all(), [""; 0]);
    assert_eq!(results_in(&events), json!([]));
    assert_eq!(client.calls(), 1);
}
