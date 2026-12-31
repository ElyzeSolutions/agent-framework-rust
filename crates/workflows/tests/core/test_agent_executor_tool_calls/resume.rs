//! The answers go back to the agent in the order of its questions.

use std::sync::Arc;

use agent_framework_core::types::{AgentResponse, Content, FunctionCall, FunctionResult, Role};
use agent_framework_workflows::{
    CheckpointStorage as _, InMemoryCheckpointStorage, Workflow, WorkflowBuilder, WorkflowEvent,
};

use super::{events, questions};
use crate::agents::{Answer, FakeAgent, answer};
use crate::helpers::shared;

#[derive(Clone, Copy, PartialEq)]
enum Way {
    /// All answers come together.
    Batch,
    /// One answer comes before the others.
    Partial,
    /// The same, and another process goes on.
    Checkpoint,
}

/// Asks these questions one time.
fn asking(questions: Vec<Content>) -> Arc<FakeAgent> {
    FakeAgent::new("agent", "ResumeCapturingAgent", move |run, _| {
        let contents = if run == 1 && !questions.is_empty() {
            questions.clone()
        } else {
            vec!["done".into()]
        };
        Answer::Whole(answer(contents))
    })
}

fn build(agent: &Arc<FakeAgent>, storage: &Arc<InMemoryCheckpointStorage>) -> Workflow {
    let build = WorkflowBuilder::new(agent).name("resume");
    build.checkpoints(shared(storage)).build().unwrap()
}

async fn check(kinds: &str, groups: &[(Role, usize)], way: Way, is_streamed: bool) {
    let asked = kinds.chars().enumerate().map(|(index, kind)| {
        let id = format!("request-{index}");
        let mut call = FunctionCall::new(format!("call-{index}"), "tool", "{}");
        call.id = Some(id.clone());
        let mut call = Content::from(call);
        if kind == 'a' {
            return Content::approval_request(id, call);
        }
        call.user_input_request = true;
        call
    });
    let asked: Vec<Content> = asked.collect();
    let mut agent = asking(asked.clone());
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let mut workflow = build(&agent, &storage);
    let run = workflow.run("Run tools".to_owned());
    let paused = questions(&events(run, is_streamed).await);
    let found: Vec<Content> = paused.iter().map(|(_, content)| content.clone()).collect();
    assert_eq!(found, asked);
    let replies: Vec<(String, Content)> = paused
        .iter()
        .map(|(request, content)| {
            let reply = match content.as_function_call() {
                Some(call) => {
                    let text = format!("result-{}", request.request_id);
                    let mut result = FunctionResult::new(&call.call_id, vec![text.into()]);
                    result.id.clone_from(&call.id);
                    result.into()
                }
                None => content.to_approval_response(true).unwrap(),
            };
            (request.request_id.clone(), reply)
        })
        .collect();
    let mut left = replies.clone();
    if way != Way::Batch {
        let (id, reply) = left.pop().unwrap();
        let events = events(workflow.resume().answer(id, reply), is_streamed).await;
        let outputs = events.iter().filter(|event| event.name() == "output");
        assert_eq!(outputs.count(), 0);
        assert_eq!(agent.runs(), 1);
    }
    let mut run = workflow.resume();
    if way == Way::Checkpoint {
        let last = storage.latest("resume").await.unwrap().unwrap();
        assert_eq!(last.pending_request_info_events.len(), asked.len() - 1);
        agent = asking(Vec::new());
        workflow = build(&agent, &storage);
        run = workflow.resume().checkpoint(last.checkpoint_id);
    }
    // The order in which the answers come does not matter.
    for (id, reply) in left.into_iter().rev() {
        run = run.answer(id, reply);
    }
    let events = events(run, is_streamed).await;
    let mut last = events.iter().filter_map(|event| match event {
        WorkflowEvent::ExecutorCompleted { data, .. } => data.first()?.to_json().ok(),
        _ => None,
    });
    let last = last.next_back().unwrap();
    let last: AgentResponse = serde_json::from_value(last["agent_response"].clone()).unwrap();
    assert_eq!(last.text(), "done");
    assert_eq!(agent.runs(), if way == Way::Checkpoint { 1 } else { 2 });
    let messages = agent.last_input();
    let found: Vec<(Role, usize)> = messages
        .iter()
        .map(|message| (message.role.clone(), message.contents.len()))
        .collect();
    assert_eq!(found, groups);
    let contents: Vec<Content> = messages.into_iter().flat_map(|one| one.contents).collect();
    let expected: Vec<Content> = replies.into_iter().map(|(_, reply)| reply).collect();
    assert_eq!(contents, expected);
}

#[tokio::test]
async fn test_agent_executor_resume_preserves_content_roles_and_request_order() {
    const USER: Role = Role::USER;
    const TOOL: Role = Role::TOOL;
    // `h` is a call for the host, `a` an approval.
    for is_streamed in [false, true] {
        check("ha", &[(TOOL, 1), (USER, 1)], Way::Batch, is_streamed).await;
        check("ah", &[(USER, 1), (TOOL, 1)], Way::Batch, is_streamed).await;
        let mixed = [(TOOL, 1), (USER, 1), (TOOL, 1)];
        check("hah", &mixed, Way::Batch, is_streamed).await;
        let joined = [(TOOL, 2), (USER, 2), (TOOL, 1)];
        check("hhaah", &joined, Way::Batch, is_streamed).await;
        check("ah", &[(USER, 1), (TOOL, 1)], Way::Partial, is_streamed).await;
        check("hah", &mixed, Way::Checkpoint, is_streamed).await;
    }
}
