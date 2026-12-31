//! What a real Functions host sends: host 4.1055, durable extension 3.15.3, on 2026-12-31. The key and the port are replaced, and the
//! request over HTTP has another address and body.

use agent_framework_azurefunctions::{AppSettings, FunctionApp};
use agent_framework_core::types::Message;
use agent_framework_durable::durabletask::wire::{
    EntityBatchResult, OrchestratorResponse, orchestrator_action::OrchestratorActionType,
};
use agent_framework_testkit::{Logs, in_time};
use serde_json::{Value, json};

use crate::host::{Echo, Host, answer, outcome};

const ORCHESTRATION: &str = include_str!("recorded/orchestration.json");
const ENTITY: &str = include_str!("recorded/entity.json");
/// The entity gave its answer: the second step of an orchestration.
const SECOND_STEP: &str = include_str!("recorded/second_step.json");
const REQUEST: &str = include_str!("recorded/request.json");

#[tokio::test]
async fn the_app_does_an_orchestration_of_a_real_host() {
    let mut app = FunctionApp::new(AppSettings::default());
    app.tasks()
        .orchestration("ask", "", [], |_, input| Ok(json!([input, "done"])))
        .unwrap();
    let app = app.into_handler().unwrap();

    let (status, body) = app.invoke("ask", ORCHESTRATION.as_bytes()).await;

    assert_eq!(status, 200);
    let response: OrchestratorResponse = answer(&body);
    assert_eq!(response.instance_id, "8cb7dfb527b84053b279466457c54784");
    assert_eq!(result(&response), json!(["go", "done"]));
}

fn result(response: &OrchestratorResponse) -> Value {
    assert!(!response.requires_history);
    let [action] = response.actions.as_slice() else {
        panic!("{} actions", response.actions.len());
    };
    let Some(OrchestratorActionType::CompleteOrchestration(end)) = &action.orchestrator_action_type
    else {
        panic!("the orchestration did not end");
    };
    serde_json::from_str(end.result.as_deref().unwrap()).unwrap()
}

/// The host writes the call and its answer into the history in the older form of the messages between entities.
#[tokio::test]
async fn an_orchestration_of_a_real_host_gets_the_answer_of_an_agent() {
    let mut app = FunctionApp::new(AppSettings::default());
    app.add_agent(Echo::named("Counter")).unwrap();
    let agent = app.orchestrated_agent("Counter").unwrap();
    app.tasks()
        .orchestration("ask_twice", "", [], move |context, input| {
            let session = agent.create_session(context)?;
            let question = Message::user(input.as_str().unwrap_or_default());
            let first = agent.run(context, &[question], &session)?;
            Ok::<Value, _>(first.text().into())
        })
        .unwrap();
    let app = app.into_handler().unwrap();

    let (status, body) = app.invoke("ask_twice", SECOND_STEP.as_bytes()).await;

    assert_eq!(status, 200);
    assert_eq!(result(&answer(&body)), "1: go");
}

/// The host writes the name of the entity in small letters into the item, and the function keeps its own name.
#[tokio::test]
async fn the_app_does_an_entity_of_a_real_host() {
    let host = Host::of(Echo::named("Counter"));

    let (status, body) = host.app.invoke("dafx-Counter", ENTITY.as_bytes()).await;

    assert_eq!(status, 200);
    let result: EntityBatchResult = answer(&body);
    assert!(!result.requires_state);
    // The recorded operation is no question for an agent.
    outcome(&result).unwrap_err();
}

#[tokio::test]
async fn the_keys_of_a_real_host_are_in_no_log_and_in_no_answer() {
    let logs = Logs::start();
    let host = Host::of(Echo::named("Counter"));

    let call = host.app.invoke("http-Counter", REQUEST.as_bytes());
    let (status, body) = in_time(call).await;

    // Nothing listens at the address of the scheduler.
    assert_eq!(status, 200);
    let answer: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(answer["Outputs"]["res"]["statusCode"], "503");
    for text in [body, logs.texts().join("\n"), format!("{:?}", host.app)] {
        assert!(!text.contains("THE-KEY-OF-THE-HOST"), "{text}");
    }
}
