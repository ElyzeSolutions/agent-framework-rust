//! What a reader of the stream sees.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, ContinuationToken, Message, OperationState, Raw,
};
use agent_framework_core::{Agent, AgentInfo, AgentStream, RunRequest};
use agent_framework_workflows::{
    AgentExecutor, DataValue, Workflow, WorkflowBuilder, WorkflowEvent,
};
use serde_json::json;

use crate::agents::{Answer, FakeAgent, answer, info, update};
use crate::helpers::{done, named, streamed};

#[tokio::test]
async fn test_agent_executor_streaming_finalizes_stream_and_runs_result_hooks() {
    struct Hooked(AgentInfo, Arc<AtomicBool>);

    impl Agent for Hooked {
        fn info(&self) -> &AgentInfo {
            &self.0
        }

        fn respond(&self, _: RunRequest) -> AgentStream {
            let called = Arc::clone(&self.1);
            let updates = futures_util::stream::iter([Ok(update(vec!["hook test".into()]))]);
            let finish = |updates: Vec<_>| Ok(crate::agents::joined(&updates));
            AgentStream::from_updates(updates, finish).map_response(move |response| {
                called.store(true, Ordering::SeqCst);
                Ok(response)
            })
        }
    }

    let called = Arc::new(AtomicBool::new(false));
    let agent = Hooked(info("hook_agent", "HookAgent"), Arc::clone(&called));
    let executor = AgentExecutor::new(Arc::new(agent)).id("hook_exec");
    let workflow = WorkflowBuilder::new(executor.build().unwrap());
    let run = workflow.build().unwrap().run("run hook test".to_owned());
    let events = streamed(run).await;
    assert_eq!(named(&events, "output").len(), 1);
    assert!(called.load(Ordering::SeqCst));
}

fn workflow(agent: Arc<FakeAgent>) -> Workflow {
    let executor = AgentExecutor::new(agent).id("computer").build().unwrap();
    WorkflowBuilder::new(executor).build().unwrap()
}

fn click() -> Content {
    let actions = vec![json!({"type": "click", "x": 1, "y": 2})];
    Content::computer_call("computer-item", "computer-call", actions).unwrap()
}

/// An update of an operation that the caller could continue later.
fn with_token(contents: Vec<Content>) -> AgentResponseUpdate {
    let token = json!({"resume": "token"}).as_object().unwrap().clone();
    AgentResponseUpdate {
        response_id: Some("computer-response".to_owned()),
        continuation_token: Some(ContinuationToken(token)),
        operation_state: Some(OperationState::InProgress),
        ..update(contents)
    }
}

fn end(response_id: Option<&str>) -> AgentResponseUpdate {
    AgentResponseUpdate {
        response_id: response_id.map(str::to_owned),
        operation_state: Some(OperationState::Terminal),
        ..AgentResponseUpdate::default()
    }
}

/// The updates in the events with this name.
fn updates(events: &[WorkflowEvent], name: &str) -> Vec<AgentResponseUpdate> {
    let events = named(events, name).into_iter();
    events
        .filter_map(|event| event.data()?.get::<AgentResponseUpdate>())
        .collect()
}

/// One update says that the operation is over, and no output is empty.
fn check_end(events: &[WorkflowEvent]) {
    let marks = updates(events, "intermediate");
    assert_eq!(marks, [end(Some("computer-response"))]);
    let outputs = updates(events, "output");
    assert!(outputs.iter().all(|output| !output.contents.is_empty()));
}

#[tokio::test]
async fn test_agent_executor_preserves_terminal_state_for_deferred_computer_request() {
    let agent = FakeAgent::new("paused", "Paused", |_, _| {
        let first = AgentResponseUpdate {
            contents: vec!["Tool round completed.".into()],
            ..end(Some("tool-response"))
        };
        let last = end(Some("computer-response"));
        Answer::Updates(vec![first, with_token(vec![click()]), last])
    });
    let run = workflow(agent).run("Use the computer".to_owned());
    let events = streamed(run).await;
    check_end(&events);
    assert_eq!(named(&events, "request_info").len(), 1);
}

#[tokio::test]
async fn test_agent_executor_preserves_terminal_state_after_computer_call_completes() {
    let agent = FakeAgent::new("completed", "Completed", |_, _| {
        let mut made = click();
        made.user_input_request = false;
        let answer = AgentResponse {
            operation_state: Some(OperationState::Terminal),
            ..answer(vec![made])
        };
        Answer::Both(vec![with_token(vec![click()]), end(None)], answer)
    });
    let run = workflow(agent).run("Use the computer".to_owned());
    let events = streamed(run).await;
    check_end(&events);
    assert_eq!(named(&events, "request_info").len(), 0);
    let [output] = &updates(&events, "output")[..] else {
        panic!("one output: {events:?}");
    };
    let call = output.contents[0].as_computer_call().unwrap();
    assert!(call.informational_only && !output.contents[0].user_input_request);
}

#[tokio::test]
async fn test_agent_executor_workflow_with_non_copyable_raw_representation() {
    struct NoCopy;

    let first = FakeAgent::new("a", "AgentA", |_, _| {
        let mut answer = AgentResponse::from(Message::assistant("reply from AgentA"));
        answer.raw = Raw::new(NoCopy);
        Answer::Whole(answer)
    });
    let second = FakeAgent::counting("b", "AgentB");
    let first = AgentExecutor::new(first).id("exec_a").build().unwrap();
    let second = AgentExecutor::new(second).id("exec_b").build().unwrap();
    let workflow = WorkflowBuilder::new(&first).edge(&first, &second);
    let run = workflow.build().unwrap().run("hello".to_owned());
    let result = done(run).await;
    let completed: Vec<_> = result
        .events()
        .iter()
        .filter_map(|event| match event {
            WorkflowEvent::ExecutorCompleted { executor_id, data }
                if &**executor_id == "exec_a" =>
            {
                Some(data)
            }
            _ => None,
        })
        .collect();
    let [data] = completed[..] else {
        panic!("one completion");
    };
    let answers = data.iter().filter_map(DataValue::get::<AgentResponse>);
    let answers: Vec<_> = answers.collect();
    assert_eq!(answers[0].text(), "reply from AgentA");
    assert!(answers[0].raw.get::<NoCopy>().is_some());
}
