//! The host works on a computer for the model.

use std::sync::Arc;

use agent_framework_core::types::{Content, ErrorKind, Role, SafetyCheck};
use agent_framework_testkit::{FakeClient, Reply, answer, say, update};
use agent_framework_workflows::{
    CheckpointStorage as _, InMemoryCheckpointStorage, Workflow, WorkflowBuilder,
};
use serde_json::json;

use super::{events, last_request, questions};
use crate::agents::LoopAgent;
use crate::helpers::{done, read, shared, soon};

pub(super) const COMPLETE: &str = "Computer task complete.";

fn check(id: &str) -> SafetyCheck {
    SafetyCheck {
        id: id.to_owned(),
        message: Some("Review before clicking.".to_owned()),
        ..SafetyCheck::default()
    }
}

/// A call for a computer. The number is in its ids.
pub(super) fn click(number: usize) -> Content {
    let actions = vec![json!({"type": "click", "x": 1, "y": 2})];
    let (id, call_id) = (
        format!("computer-item-{number}"),
        format!("computer-call-{number}"),
    );
    let mut call = Content::computer_call(id, call_id, actions).unwrap();
    let checks = vec![check(&format!("safety-{number}"))];
    call.as_computer_call_mut().unwrap().pending_safety_checks = Some(checks);
    call
}

/// The screen after the call, with the confirmed checks.
pub(super) fn screen(number: usize) -> Content {
    let image = Content::data(format!("screen-{number}"), "image/png");
    let mut result = unconfirmed(number, Some(image));
    let checks = vec![check(&format!("safety-{number}"))];
    result
        .as_computer_result_mut()
        .unwrap()
        .acknowledged_safety_checks = Some(checks);
    result
}

fn unconfirmed(number: usize, image: Option<Content>) -> Content {
    Content::computer_result(format!("computer-call-{number}"), image).unwrap()
}

/// A model that wants two clicks at the same time.
pub(super) fn two_clicks() -> FakeClient {
    FakeClient::new([answer(vec![click(1), click(2)]), say(COMPLETE)])
}

pub(super) fn workflow(client: &FakeClient) -> Workflow {
    let agent = LoopAgent::new("ComputerAgent", client, &[]);
    WorkflowBuilder::new(&agent)
        .name("computer")
        .build()
        .unwrap()
}

#[tokio::test]
async fn test_workflow_rejects_duplicate_or_missing_computer_request_ids_before_emitting() {
    let mut nameless = click(1);
    nameless.as_computer_call_mut().unwrap().id = String::new();
    let double = || vec![click(1), click(1)];
    let apart = double()
        .into_iter()
        .map(|call| update(vec![call]))
        .collect::<Vec<_>>();
    let cases: Vec<(Reply, bool)> = vec![
        (answer(double()).into(), false),
        (answer(double()).into(), true),
        (answer(vec![nameless.clone()]).into(), false),
        (answer(vec![nameless]).into(), true),
        (apart.into(), true),
    ];
    for (reply, is_streamed) in cases {
        let run = workflow(&FakeClient::new([reply])).run("Use the computer".to_owned());
        let (events, error) = if is_streamed {
            soon(read(run.stream())).await
        } else {
            (Vec::new(), soon(run.into_future()).await.err())
        };
        let error = error.unwrap();
        assert_eq!(error.kind(), ErrorKind::AgentInvalidResponse);
        let text = error.message();
        assert!(
            text.contains("Duplicate") || text.contains("non-empty"),
            "{text}"
        );
        assert_eq!(questions(&events).len(), 0);
    }
}

#[tokio::test]
async fn test_workflow_computer_response_batch_prevalidates_before_consuming_requests() {
    let client = two_clicks();
    let workflow = workflow(&client);
    done(workflow.run("Use the computer".to_owned())).await;
    let answers = |second: Content| {
        let run = workflow.resume().answer("computer-item-1", screen(1));
        run.answer("computer-item-2", second)
    };
    let wrong = soon(answers(unconfirmed(2, None)).into_future()).await;
    let error = wrong.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AgentInvalidResponse);
    assert!(error.message().contains("explicitly acknowledge exactly"));
    assert_eq!(workflow.open_requests().len(), 2);
    let other = soon(answers(screen(3)).into_future()).await.unwrap_err();
    assert!(
        other
            .message()
            .contains("must match its pending computer call ID")
    );

    let result = done(answers(screen(2))).await;
    assert_eq!(result.output_values().len(), 1);
    assert_eq!(client.calls(), 2);
}

#[tokio::test]
async fn test_workflow_parallel_computer_results_keep_request_order() {
    for (is_streamed, is_restored) in [(false, false), (true, false), (false, true)] {
        let client = two_clicks();
        let storage = Arc::new(InMemoryCheckpointStorage::new());
        let build = || {
            let agent = LoopAgent::new("ComputerAgent", &client, &[]);
            let build = WorkflowBuilder::new(&agent).name("computer");
            build.checkpoints(shared(&storage)).build().unwrap()
        };
        let mut workflow = build();
        let run = workflow.run("Use the computer".to_owned());
        let paused = questions(&events(run, is_streamed).await);
        let calls = paused
            .iter()
            .filter_map(|(_, content)| content.as_computer_call());
        let calls: Vec<&str> = calls.map(|call| call.call_id.as_str()).collect();
        assert_eq!(calls, ["computer-call-1", "computer-call-2"]);
        let run = workflow.resume().answer("computer-item-2", screen(2));
        let partial = events(run, is_streamed).await;
        assert!(partial.iter().all(|event| event.name() != "output"));
        assert_eq!(client.calls(), 1);

        let mut run = workflow.resume();
        if is_restored {
            let last = storage.latest("computer").await.unwrap().unwrap();
            workflow = build();
            run = workflow.resume().checkpoint(last.checkpoint_id);
        }
        let resumed = events(run.answer("computer-item-1", screen(1)), is_streamed).await;
        assert!(resumed.iter().any(|event| event.name() == "output"));
        let parts = last_request(&client).into_iter();
        let results = parts.filter(|(message, _)| message.role == Role::TOOL);
        let results: Vec<Content> = results.map(|(_, content)| content).collect();
        assert_eq!(results, [screen(1), screen(2)]);
    }
}
