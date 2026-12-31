//! The model uses a computer in a workflow. Only a person or a program outside has the screen, so the workflow asks for it.

use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Content};
use agent_framework_core::{ChatOptions, Tool};
use agent_framework_testkit::{in_time, tool};
use agent_framework_workflows::{
    RequestInfo, Workflow, WorkflowBuilder, WorkflowEvent, WorkflowRun,
};
use futures_util::StreamExt as _;
use serde_json::{Value, json};

use super::script::{Script, reply, says};
use crate::requests::list;

/// An agent with this service that keeps nothing there, as the only node.
fn workflow(service: &Script, tools: &[Tool]) -> Workflow {
    let options = ChatOptions {
        store: Some(false),
        ..ChatOptions::default()
    };
    let agent = ChatAgent::builder(service.client()).name("ComputerAgent");
    let agent = agent.tools(tools.to_vec()).options(&options).build();
    WorkflowBuilder::new(&Arc::new(agent.unwrap()))
        .build()
        .unwrap()
}

/// The contents of all outputs, and the open questions.
async fn play(run: WorkflowRun, is_streamed: bool) -> (Vec<Content>, Vec<RequestInfo>) {
    if !is_streamed {
        let result = in_time(run).await.unwrap();
        let answers = result.outputs::<AgentResponse>().into_iter();
        let messages = answers.flat_map(|answer| answer.messages);
        let contents = messages.flat_map(|message| message.contents).collect();
        return (contents, result.requests().into_iter().cloned().collect());
    }
    let events: Vec<_> = in_time(run.stream().collect::<Vec<_>>()).await;
    let (mut contents, mut requests) = (Vec::new(), Vec::new());
    for event in events {
        let event = event.unwrap();
        if let WorkflowEvent::Request(request) = &event {
            requests.push(request.clone());
        } else if event.name() == "output" {
            contents.extend(event.output::<AgentResponseUpdate>().unwrap().contents);
        }
    }
    (contents, requests)
}

fn computer_call(id: &str, call_id: &str) -> Value {
    json!({
        "type": "computer_call",
        "id": id,
        "call_id": call_id,
        "actions": [{"type": "screenshot"}],
        "pending_safety_checks": [],
        "status": "completed",
    })
}

#[tokio::test]
async fn test_completed_computer_pair_does_not_pause_workflow() {
    for is_streamed in [false, true] {
        let output = json!({
            "type": "computer_call_output",
            "id": "cco_1",
            "call_id": "call_1",
            "output": {"type": "computer_screenshot", "file_id": "file_1"},
            "status": "completed",
        });
        let pair = json!([computer_call("cu_1", "call_1"), output]);
        let service = Script::new([reply("response-1", pair)]);
        let run = workflow(&service, &[]).run("Use the computer".to_owned());
        let (contents, requests) = play(run, is_streamed).await;
        assert_eq!(requests.len(), 0);
        let [call, result] = &contents[..] else {
            panic!("{contents:?}");
        };
        assert_eq!(call.as_computer_call().unwrap().call_id, "call_1");
        assert_eq!(result.as_computer_result().unwrap().call_id, "call_1");
        assert_eq!(service.bodies().len(), 1);
    }
}

#[tokio::test]
async fn test_openai_mixed_computer_and_function_waits_for_screenshot() {
    for is_streamed in [false, true] {
        for function_first in [false, true] {
            mixed(is_streamed, function_first).await;
        }
    }
}

async fn mixed(is_streamed: bool, function_first: bool) {
    let function = json!({
        "type": "function_call",
        "id": "fc_1",
        "call_id": "function_1",
        "name": "local_compute",
        "arguments": "{}",
        "status": "completed",
    });
    let mut output = vec![computer_call("cu_1", "computer_1"), function];
    let mut expected = ["computer_call_output", "function_call_output"];
    if function_first {
        output.reverse();
        expected.reverse();
    }
    let service = Script::new([
        reply("response-1", output.into()),
        reply("response-2", json!([says("Done.")])),
    ]);
    let local = tool("local_compute", &[], |_| "local result".to_owned());
    let workflow = workflow(&service, std::slice::from_ref(&local));
    let (_, requests) = play(workflow.run("Use both".to_owned()), is_streamed).await;
    let [request] = &requests[..] else {
        panic!("one question: {requests:?}");
    };
    let asked: Content = request.data.get().unwrap();
    assert_eq!(asked.as_computer_call().unwrap().call_id, "computer_1");
    assert_eq!((local.call_count(), service.bodies().len()), (1, 1));

    let image = Content::data(b"png", "image/png");
    let screenshot = Content::computer_result("computer_1", Some(image)).unwrap();
    let resumed = workflow.resume().answer(&*request.request_id, screenshot);
    let (contents, requests) = play(resumed, is_streamed).await;
    assert_eq!(requests.len(), 0);
    assert_ne!(contents.len(), 0);
    let bodies = service.bodies();
    assert_eq!((local.call_count(), bodies.len()), (1, 2));
    let input = list(&bodies[1]["input"]);
    let kinds = input.iter().filter_map(|item| item["type"].as_str());
    let results: Vec<_> = kinds
        .filter(|kind| kind.ends_with("_call_output"))
        .collect();
    assert_eq!(results, expected);
}
