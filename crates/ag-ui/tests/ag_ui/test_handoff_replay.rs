//! Agents that give the conversation to each other. The screen gets their calls in a form that it can send back.

use std::collections::BTreeSet;

use agent_framework_ag_ui::{AgUiWorkflow, Endpoint};
use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Message, Role};
use agent_framework_core::{AgentExt as _, ChatOptions, ChatRequest, Session};
use agent_framework_orchestrations::HandoffBuilder;
use agent_framework_testkit::{FakeClient, in_time};
use agent_framework_workflows::Workflow;

use crate::support::workflow::{place, place_of, run};
use crate::support::*;

/// The ids of calls that have no result behind them. A real model service refuses such a request.
fn open_calls(request: &ChatRequest) -> BTreeSet<String> {
    let mut open = BTreeSet::new();
    let contents = request.messages.visible().flat_map(|one| &one.contents);
    for content in contents {
        if let Some(call) = content.as_function_call() {
            open.insert(call.call_id.clone());
        } else if let Some(result) = content.as_function_result() {
            open.remove(&result.call_id);
        }
    }
    open
}

/// The first agent gives the conversation away one time, and answers itself after that.
fn triage() -> FakeClient {
    FakeClient::new([
        calls("handoff_to_specialist", "handoff-call", json!({})),
        says("Triage follow-up response"),
    ])
}

fn handoffs(triage: &FakeClient) -> Workflow {
    let agent = |name: &str, client: FakeClient| {
        let agent = ChatAgent::builder(client).id(name).name(name);
        agent.save_each_call(true).build().unwrap()
    };
    let specialist =
        FakeClient::new([says("Specialist response 1"), says("Specialist response 2")]);
    let (triage, specialist) = (
        agent("triage", triage.clone()),
        agent("specialist", specialist),
    );
    let ends = |messages: &[Message]| {
        let last = messages.last();
        last.is_some_and(|last| last.role == Role::ASSISTANT && !last.text().is_empty())
    };
    let builder = HandoffBuilder::new([&triage, &specialist]).termination_condition(ends);
    builder.start_agent(&triage).build().unwrap()
}

#[tokio::test]
async fn test_real_handoff_runner_emits_replayable_tool_result() {
    let client = triage();
    let workflow = AgUiWorkflow::new(handoffs(&client));
    let events = run(&workflow, &user("Route this request")).await;
    let about = items(&events).filter(|event| event["toolCallId"] == "handoff-call");
    let about: Value = about
        .filter(|event| event["type"] != "TOOL_CALL_ARGS")
        .cloned()
        .collect();
    let expected = ["TOOL_CALL_START", "TOOL_CALL_END", "TOOL_CALL_RESULT"];
    assert_eq!(types(&about), expected);
    let result: Value = serde_json::from_str(about[2]["content"].as_str().unwrap()).unwrap();
    assert_eq!(result, json!({"handoff_to": "specialist"}));
    let result = place(&events, "TOOL_CALL_RESULT", "handoff-call");
    assert!(result < place_of(&events, "RUN_FINISHED"));
}

#[tokio::test]
async fn test_outer_agent_replays_balanced_handoff_on_second_turn() {
    let model = triage();
    let own = model.clone();
    let workflow = AgUiWorkflow::per_thread(move |_| Ok(handoffs(&own)));
    let endpoint = Endpoint::builder(workflow).keepalive(None).single_user();
    let outer = client(Direct(endpoint.build().unwrap()));
    let options = ChatOptions {
        metadata: object(&json!({"thread_id": "handoff-thread"})),
        ..ChatOptions::default()
    };
    let outer = ChatAgent::builder(outer)
        .name("outer")
        .options(&options)
        .build()
        .unwrap();
    let session = Session::new();
    let first = outer.run("Route this request").session(&session);
    let first = in_time(async { first.await }).await.unwrap();
    let second = outer.run("Continue on the same thread").session(&session);
    let second = in_time(async { second.await }).await.unwrap();

    let first = as_json(&first.messages);
    let places = |kind: &str| -> Vec<usize> {
        let mut places = Vec::new();
        for (place, message) in items(&first).enumerate() {
            let own = items(&message["contents"]).filter(|one| one["type"] == kind);
            places.extend(own.map(|one| {
                assert_eq!(one["call_id"], "handoff-call");
                place
            }));
        }
        places
    };
    let (called, answered) = (places("function_call"), places("function_result"));
    assert_eq!((called.len(), answered.len()), (1, 1), "{first}");
    assert!(called < answered);
    assert_eq!(second.text(), "Triage follow-up response");
    let requests = model.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(open_calls(&requests[1]), BTreeSet::new());
}
