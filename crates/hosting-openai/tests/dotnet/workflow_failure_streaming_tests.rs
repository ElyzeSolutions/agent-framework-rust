//! `WorkflowFailureStreamingTests.cs`

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, Error, ErrorContent, ErrorKind, Message, Raw,
    Result,
};
use agent_framework_hosting::AgentState;
use agent_framework_hosting_openai::responses::{
    ResponseEvents, ResponseHead, ResponsesServer, ResponsesSettings, StepRule,
};
use agent_framework_testkit::{Logs, in_time};
use agent_framework_workflows::{
    Context, DataValue, ErrorDetails, Executor, WorkflowAgent, WorkflowBuilder, WorkflowEvent,
};
use serde_json::{Value, json};

use crate::site::Site;

const SECRET: &str = "The step could not reach its backing store.";
const STEP: &str = "failing-step";
const GENERAL: &str = "An error occurred while executing the workflow.";

/// An update of a workflow. `text` is what the program lets the caller know.
fn update(event: WorkflowEvent, text: Option<&str>) -> AgentResponseUpdate {
    let error = |text: &str| {
        Content::from(ErrorContent {
            message: Some(text.to_owned()),
            ..ErrorContent::default()
        })
    };
    AgentResponseUpdate {
        raw: Raw::new(event),
        ..AgentResponseUpdate::new(text.map(error).into_iter().collect())
    }
}

/// The details have the secret, as in a process that allows private data in its log.
fn details() -> ErrorDetails {
    ErrorDetails::new(&Error::new(ErrorKind::Agent, SECRET), true)
}

fn invoked() -> WorkflowEvent {
    WorkflowEvent::ExecutorInvoked {
        executor_id: Arc::from(STEP),
        data: DataValue::json(json!("input")),
    }
}

fn failed() -> WorkflowEvent {
    WorkflowEvent::ExecutorFailed {
        executor_id: Arc::from(STEP),
        details: details(),
    }
}

/// All events of an answer with these updates. The first update that cannot go on ends it.
fn collect(updates: &[AgentResponseUpdate]) -> Vec<Value> {
    let mut events = ResponseEvents::new(ResponseHead::new("resp_test", Some("conv_test")))
        .with_steps(StepRule::Show);
    let mut all = events.start();
    let mut end = Ok(AgentResponse::default());
    for update in updates {
        match events.update(update) {
            Ok(next) => all.extend(next),
            Err(error) => {
                end = Err(error);
                break;
            }
        }
    }
    all.extend(match end {
        Ok(answer) => events.finish(Ok(&answer)),
        Err(error) => events.finish(Err(error)),
    });
    all.iter().map(|event| event.data().clone()).collect()
}

fn of_type<'a>(events: &'a [Value], name: &str) -> Vec<&'a Value> {
    let events = events.iter().filter(|event| event["type"] == name);
    events.collect()
}

/// The only finished item. It is a step that failed.
fn failed_step(events: &[Value]) -> &Value {
    let done = of_type(events, "response.output_item.done");
    assert_eq!(done.len(), 1, "{events:?}");
    let item = &done[0]["item"];
    assert_eq!(item["type"], "executor_action");
    assert_eq!(item["status"], "failed");
    item
}

#[test]
fn executor_failed_event_uses_host_selected_error_content_async() {
    let text = "The step could not be completed.";
    let events = collect(&[update(failed(), Some(text))]);
    let item = failed_step(&events);
    assert_eq!(item["executor_id"], STEP);
    assert_eq!(item["error"], text);
}

#[test]
fn executor_failed_event_without_error_content_uses_generic_message_async() {
    let events = collect(&[update(failed(), None)]);
    assert_eq!(failed_step(&events)["error"], GENERAL);
    assert!(!json!(events).to_string().contains(SECRET));
}

#[test]
fn executor_failed_event_preserves_item_correlation_and_ordering_async() {
    let events = collect(&[update(invoked(), None), update(failed(), Some(GENERAL))]);
    let added = of_type(&events, "response.output_item.added");
    let done = of_type(&events, "response.output_item.done");
    assert_eq!((added.len(), done.len()), (1, 1), "{events:?}");
    assert_eq!(added[0]["item"]["id"], done[0]["item"]["id"]);
    assert_eq!(added[0]["output_index"], done[0]["output_index"]);
    assert_eq!(failed_step(&events)["status"], "failed");
    let number = |event: &Value| event["sequence_number"].as_u64().unwrap();
    assert!(number(added[0]) < number(done[0]));
    assert_eq!(events.last().unwrap()["type"], "response.completed");
}

/// .NET throws here, and its server turns the error into the last event. Here this is one step.
#[test]
fn workflow_error_event_fails_with_host_selected_error_text_async() {
    let own = "The workflow could not be completed.";
    for (text, expected) in [(Some(own), own), (None, GENERAL)] {
        let event = WorkflowEvent::Failed { details: details() };
        let events = collect(&[update(event, text)]);
        let last = events.last().unwrap();
        assert_eq!(last["type"], "response.failed");
        assert_eq!(last["response"]["error"]["message"], expected);
        assert!(!json!(events).to_string().contains(SECRET));
    }
}

/// A server whose workflow fails at each turn.
fn site() -> Site {
    let state = AgentState::from_factory_each_time(
        "failing-workflow",
        async || -> Result<WorkflowAgent> {
            let fail = |_: Vec<Message>, _: Context<(), Message>| async move {
                Err(Error::new(ErrorKind::Agent, SECRET).into())
            };
            let step = Executor::function(STEP, fail)?;
            let flow = WorkflowBuilder::new(&step)
                .name("failing-workflow")
                .build()?;
            flow.as_agent().build()
        },
    );
    let server = ResponsesServer::new(state).settings(ResponsesSettings {
        steps: StepRule::Show,
        ..ResponsesSettings::default()
    });
    Site::new(|rule, limits| server.router(rule, limits))
}

/// .NET has a setting that shows the reason to the caller. Here it is in no answer, and in the log only when private data is allowed.
#[tokio::test]
async fn hosted_workflow_failure_non_streaming_returns_server_error_with_host_selected_text_async()
{
    let logs = Logs::start();
    let answer = site().post("/responses", &json!({"input": "hello"})).await;
    assert!(!answer.text.contains(SECRET) && !answer.text.contains("failing-step"));
    let error = answer.error(500);
    assert_ne!(error, "");
    let lines = logs.texts().join("\n");
    assert!(!lines.contains(SECRET), "{lines}");
}

/// The answer says which step failed, and nothing about the reason.
fn check_failed(answer: &Value) {
    assert_eq!(answer["status"], "failed");
    assert_eq!(answer["error"]["code"], "server_error");
    assert_eq!(answer["error"]["message"], GENERAL);
    let output = answer["output"].as_array().unwrap();
    let steps = output.iter().filter(|item| item["status"] == "failed");
    let steps: Vec<_> = steps.collect();
    assert_eq!(steps.len(), 1, "{answer}");
    assert_eq!(steps[0]["type"], "executor_action");
    assert_eq!(steps[0]["executor_id"], STEP);
    assert_eq!(steps[0]["error"], GENERAL);
}

/// .NET can read the events of each streamed answer again. Here only an answer in the background has them, as in the service of OpenAI.
#[tokio::test]
async fn hosted_workflow_failure_streaming_ends_failed_with_host_selected_text_async() {
    let site = site();
    for in_background in [false, true] {
        let body = json!({"input": "hello", "stream": true, "background": in_background});
        let answer = site.post("/responses", &body).await;
        assert!(!answer.text.contains(SECRET), "{}", answer.text);
        let events = answer.events();
        assert_eq!(failed_step(&events)["executor_id"], STEP);
        let last = events.last().unwrap();
        assert_eq!(last["type"], "response.failed");
        check_failed(&last["response"]);

        let path = format!("/responses/{}", last["response"]["id"].as_str().unwrap());
        let stored = site.send("GET", &path, "").await;
        assert!(!stored.text.contains(SECRET), "{}", stored.text);
        check_failed(&stored.json());
        if in_background {
            let again = site.send("GET", &format!("{path}?stream=true"), "").await;
            assert_eq!(again.events(), events);
        }
    }
}

#[tokio::test]
async fn hosted_workflow_failure_background_stores_failed_response_with_host_selected_text_async() {
    let site = site();
    let body = json!({"input": "hello", "background": true});
    let answer = site.post("/responses", &body).await;
    assert_eq!(answer.status, 202);
    let path = format!("/responses/{}", answer.json()["id"].as_str().unwrap());
    let stored = in_time(async {
        loop {
            let stored = site.send("GET", &path, "").await;
            let status = stored.json()["status"].clone();
            if status != "queued" && status != "in_progress" {
                return stored;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    });
    let stored = stored.await;
    assert!(!stored.text.contains(SECRET), "{}", stored.text);
    check_failed(&stored.json());
}
