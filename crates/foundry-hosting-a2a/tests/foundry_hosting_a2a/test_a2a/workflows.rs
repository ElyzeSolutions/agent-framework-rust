//! The host for a workflow.

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_testkit::{Act, ActingAgent, Logs};
use serde_json::json;

use crate::support::flows::{Watch, echo, flow_host};
use crate::support::sessions::until;
use crate::support::{Caller, answer, message, on, state, status_text, text};

const FAILED: &str = "The agent could not complete the request.";

fn echoing() -> Caller {
    Caller::local(flow_host(|_| echo()))
}

#[tokio::test]
async fn test_workflow_task_returns_its_outputs_as_an_artifact() {
    let task = echoing().send(text("echo me")).await;
    assert_eq!(state(&task), "TASK_STATE_COMPLETED");
    assert_eq!(answer(&task), ["echo me"]);
}

/// In Python the host opens and closes the agents. Here an agent is closed when nobody has it any more.
#[tokio::test]
async fn test_workflow_closes_context_managed_agents_on_every_exit() {
    for scenario in ["success", "invalid_input", "run_failure"] {
        let logs = Logs::start();
        let error = Error::new(ErrorKind::Agent, "secret workflow detail");
        let agent = ActingAgent::new(match scenario {
            "run_failure" => Act::Break(Vec::new(), error),
            _ => Act::say("done"),
        });
        let watch = Watch::default();
        let make = watch.clone();
        let caller = Caller::local(flow_host(move |_| make.asking(&agent)));
        if scenario == "invalid_input" {
            let image = json!({"raw": "AAEC", "mediaType": "image/png"});
            caller.refused(message(image)).await;
        } else {
            let task = caller.send(text("hello")).await;
            if scenario == "success" {
                assert_eq!(state(&task), "TASK_STATE_COMPLETED");
                assert_eq!(answer(&task), ["done"]);
            } else {
                assert_eq!(state(&task), "TASK_STATE_FAILED");
                assert_eq!(status_text(&task), FAILED);
                let texts = logs.texts().join("\n");
                assert!(texts.contains("A2A workflow run failed"), "{texts}");
                assert!(!texts.contains("secret workflow detail"), "{texts}");
            }
        }
        assert_eq!(watch.living(2), 0, "{scenario}");
    }
}

#[tokio::test]
async fn test_workflow_tasks_cannot_be_continued() {
    let caller = echoing();
    let task = caller.send(text("echo me")).await;
    let (_, reason) = caller.refused(on(&task, text("again"))).await;
    assert_eq!(
        reason,
        "A2A workflow hosting runs each task once. Send a new message without a task ID."
    );
}

#[tokio::test]
async fn test_workflow_factory_failure_reports_only_host_authored_text() {
    let logs = Logs::start();
    let host = flow_host(|_| Err(Error::new(ErrorKind::Workflow, "secret detail")));
    let (_, reason) = Caller::local(host).refused(text("echo me")).await;
    assert_eq!(reason, FAILED);
    let texts = logs.texts().join("\n");
    assert!(texts.contains("The A2A workflow factory failed"), "{texts}");
    assert!(!texts.contains("secret detail"), "{texts}");
}

#[tokio::test]
async fn test_cancelled_workflow_closes_context_managed_agent() {
    let agent = ActingAgent::new(Act::Wait(Vec::new()));
    let watch = Watch::default();
    let (make, own) = (watch.clone(), agent.clone());
    let caller = Caller::local(flow_host(move |_| make.asking(&own)));
    let task = caller.begin(text("hi")).await;
    agent.until_open(1).await;
    assert_eq!(watch.living(2), 1);
    let canceled = caller.cancel(&task).await;
    assert_eq!(state(&canceled), "TASK_STATE_CANCELED");
    until(|| watch.living(2) == 0).await;
    assert_eq!(agent.open_runs(), 0);
}
