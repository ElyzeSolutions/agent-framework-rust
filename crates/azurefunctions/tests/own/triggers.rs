//! The calls of the Functions host.

use std::time::Duration;

use agent_framework_azurefunctions::{AppHandler, AppSettings, FunctionApp};
use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_durable::durabletask::wire::{
    EntityBatchRequest, EntityBatchResult, OperationRequest, OrchestratorRequest,
    OrchestratorResponse,
};
use agent_framework_durable::worker::{ActivityCall, ActivityHandler, Fault};
use agent_framework_testkit::Logs;
use prost_types::value::Kind;
use serde_json::{Value, json};

use crate::host::{Echo, Host, answer, app, call};

const SECRET: &str = "the-key-of-the-function";

struct Shout;

impl ActivityHandler for Shout {
    fn call(&self, call: ActivityCall) -> BoxFuture<'_, Result<Value, Fault>> {
        Box::pin(async move {
            match call.input {
                Value::String(text) if text == "fail" => {
                    Err(Error::new(ErrorKind::Other, "private text").into())
                }
                input => Ok(json!({"input": input, "instance": call.instance})),
            }
        })
    }
}

fn steps() -> AppHandler {
    let mut app = FunctionApp::new(AppSettings::default());
    app.tasks().activity("shout", "", Shout).unwrap();
    app.into_handler().unwrap()
}

fn no_state() -> [(String, prost_types::Value); 1] {
    let kind = Some(Kind::BoolValue(false));
    [("IncludeState".to_owned(), prost_types::Value { kind })]
}

async fn step(input: Value) -> (u16, Value) {
    let input = input.to_string();
    let body = json!({
        "Data": {"input": json!(input).to_string()},
        "Metadata": {"instanceId": "\"run-1\""},
    });
    let (status, body) = steps().invoke("shout", body.to_string().as_bytes()).await;
    (status.as_u16(), serde_json::from_str(&body).unwrap())
}

#[tokio::test]
async fn a_step_gets_its_input_and_its_instance() {
    for input in [
        json!("hello"),
        json!(5),
        json!({"a": [1, "2"]}),
        json!(null),
    ] {
        let (status, body) = step(input.clone()).await;

        assert_eq!(status, 200);
        assert_eq!(body["ReturnValue"]["input"], input);
        assert_eq!(body["ReturnValue"]["instance"], "run-1");
    }
}

#[tokio::test]
async fn a_failed_step_is_a_failed_function_without_its_text() {
    let logs = Logs::start();

    let (status, body) = step(json!("fail")).await;

    assert_eq!(status, 500);
    assert!(!body.to_string().contains("private text"));
    assert!(!logs.texts().join("\n").contains("private text"));
}

/// Without the state the entity would start a new conversation and write it over the old one.
#[tokio::test]
async fn an_item_without_its_state_goes_back() {
    let host = Host::of(Echo::named("writer"));
    let batch = EntityBatchRequest {
        instance_id: "@dafx-writer@one".to_owned(),
        operations: vec![OperationRequest {
            operation: "reset".to_owned(),
            ..OperationRequest::default()
        }],
        properties: no_state().into(),
        ..EntityBatchRequest::default()
    };

    let (status, body) = host.app.invoke("dafx-writer", &call(&batch)).await;

    assert_eq!(status, 200);
    let result: EntityBatchResult = answer(&body);
    assert!(result.requires_state);
    assert_eq!(result.results, []);
}

#[tokio::test]
async fn an_orchestration_without_its_history_goes_back() {
    let mut app = FunctionApp::new(AppSettings::default());
    app.tasks()
        .orchestration("publish", "", [], |_, input| Ok(input))
        .unwrap();
    let app = app.into_handler().unwrap();
    let request = OrchestratorRequest {
        instance_id: "run-1".to_owned(),
        properties: no_state().into(),
        ..OrchestratorRequest::default()
    };

    let (status, body) = app.invoke("publish", &call(&request)).await;

    assert_eq!(status, 200);
    let response: OrchestratorResponse = answer(&body);
    assert!(response.requires_history);
    assert_eq!(response.instance_id, "run-1");
}

/// The next program does the work. A failure would be the end of the operation.
#[tokio::test]
async fn a_program_that_stops_gives_new_work_back() {
    let host = Host::of(Echo::named("writer"));
    host.app.stop(Duration::from_secs(1)).await;
    let batch = EntityBatchRequest {
        instance_id: "@dafx-writer@one".to_owned(),
        operations: vec![OperationRequest {
            operation: "reset".to_owned(),
            ..OperationRequest::default()
        }],
        ..EntityBatchRequest::default()
    };

    let (status, body) = host.app.invoke("dafx-writer", &call(&batch)).await;

    assert_eq!(status, 200);
    let result: EntityBatchResult = answer(&body);
    assert!(result.requires_state);
}

#[tokio::test]
async fn a_call_that_nobody_can_read_is_a_failure() {
    let app = app([Echo::named("writer")]).into_handler().unwrap();
    let wrong_item = json!({"Data": {"context": "\"no base64\""}, "Metadata": {}}).to_string();

    for body in ["", "no json", "{}", wrong_item.as_str()] {
        let (status, _) = app.invoke("dafx-writer", body.as_bytes()).await;
        assert_eq!(status, 500, "{body}");
    }
    assert_eq!(app.invoke("other", b"{}").await.0, 404);
}

/// The host sends the key of the function with each request.
#[tokio::test]
async fn no_log_has_the_key_of_the_function() {
    let logs = Logs::start();
    let app = app([Echo::named("writer")]).into_handler().unwrap();
    // Nobody listens at this port, so the call cannot reach a scheduler.
    let client = json!({
        "rpcBaseUrl": "http://127.0.0.1:1", "taskHubName": "hub",
        "requiredQueryStringParameters": format!("code={SECRET}"),
    });
    let body = json!({
        "Data": {
            "req": {
                "Url": format!("http://localhost:7071/api/agents/writer/run?code={SECRET}"),
                "Method": "POST", "Query": {"code": SECRET},
                "Headers": {"x-functions-key": [SECRET], "Content-Type": ["text/plain"]},
                "Params": {}, "Body": "Hello",
            },
            "client": json!(client.to_string()).to_string(),
        },
        "Metadata": {},
    });

    let (status, answer) = app.invoke("http-writer", body.to_string().as_bytes()).await;

    assert_eq!(status, 200);
    assert!(!answer.contains(SECRET));
    let answer: Value = serde_json::from_str(&answer).unwrap();
    assert_eq!(answer["Outputs"]["res"]["statusCode"], "503");
    assert!(!logs.texts().join("\n").contains(SECRET));
    assert!(!format!("{app:?}").contains(SECRET));
}
