//! What a later run does with the values of an earlier one.

use agent_framework_core::types::{Content, FunctionCall};
use agent_framework_testkit::tool;
use agent_framework_workflows::{CheckpointStorage as _, RunValues, WorkflowBuilder};
use serde_json::json;

use super::{approve, approving, asking, capturing, chain, given, given_at, go, shared, yielded};
use crate::agents::{Answer, FakeAgent, answer};
use crate::helpers::{TempFolder, done};

#[tokio::test]
async fn test_kwargs_preserved_on_response_continuation() {
    let agent = approving("approval_agent");
    let workflow = chain(&[&agent]);
    let values = json!({"token": "abc"});
    done(go(&workflow).values(shared(values.clone()))).await;
    done(approve(&workflow)).await;
    assert_eq!(
        [given(&agent), given_at(&agent, 1)],
        [values.clone(), values]
    );
}

#[tokio::test]
async fn test_continuation_tools_preserve_existing_invocation_kwargs() {
    let workflow = WorkflowBuilder::new(asking("requester")).build().unwrap();
    let values = json!({"api_key": "secret", "model": "test-model"});
    done(go(&workflow).values(shared(values.clone()))).await;
    let run = workflow.resume().answer("child-request", "yes".to_owned());
    let run = run.tools([tool("other", &[], |_| String::new())]);
    assert_eq!(yielded(run).await, [values]);
}

#[tokio::test]
async fn test_empty_function_invocation_kwargs_clears_previous() {
    let agent = capturing("clearing_agent");
    let workflow = chain(&[&agent]);
    done(go(&workflow).values(RunValues::new().with("key", "value"))).await;
    done(go(&workflow).values(RunValues::new())).await;
    assert_eq!(given(&agent), json!({"key": "value"}));
    assert_eq!(given_at(&agent, 1), json!({}));
}

#[tokio::test]
async fn test_workflow_cancellation_normalizes_tools_for_resumed_agent() {
    let agent = FakeAgent::new("approval_agent", "approval_agent", |run, _| {
        let ask = |number| {
            let call = FunctionCall::new(format!("call-{number}"), "client_tool", "{}");
            Content::approval_request(format!("approval-{number}"), call)
        };
        let contents = if run == 1 {
            vec![ask(0), ask(1)]
        } else {
            vec![Content::text("resumed")]
        };
        Answer::Whole(answer(contents))
    });
    let workflow = chain(&[&agent]);
    done(go(&workflow)).await;
    done(approve(&workflow)).await;
    assert_eq!(agent.runs(), 1);
    let run = workflow.resume().cancel(["approval-1"]);
    done(run.tools([tool("client_tool", &[], |_| "client result".into())])).await;
    let requests = agent.requests();
    let tools: Vec<_> = requests[1]
        .options
        .tools
        .iter()
        .map(agent_framework_core::Tool::name)
        .collect();
    assert_eq!(tools, ["client_tool"]);
}

#[tokio::test]
async fn test_collision_free_kwargs_survive_file_checkpoint_restore() {
    let folder = TempFolder::new();
    let storage = folder.storage();
    let build = |first| {
        let agents = [first, capturing("sibling")];
        let build = WorkflowBuilder::new(&agents[0]).edge(&agents[0], &agents[1]);
        let build = build.name("collision");
        let build = build.checkpoints(crate::helpers::shared(&storage));
        (build.build().unwrap(), agents)
    };
    let (workflow, [global, _]) = build(approving("__global__"));
    let values = shared(json!({"shared": "G", "overridden": "global"}))
        .with_for("__global__", "special", "A")
        .with_for("__global__", "overridden", "specific");
    done(go(&workflow).values(values)).await;
    let expected = json!({"shared": "G", "special": "A", "overridden": "specific"});
    assert_eq!(given(&global), expected);

    let last = storage.latest("collision").await.unwrap().unwrap();
    let (workflow, [_, sibling]) = build(capturing("__global__"));
    let run = workflow.resume().checkpoint(&last.checkpoint_id);
    let requests = done(run).await;
    assert_eq!(requests.requests()[0].request_id, "r1");
    done(approve(&workflow)).await;
    let expected = json!({"shared": "G", "overridden": "global"});
    assert_eq!(given(&sibling), expected);
}
