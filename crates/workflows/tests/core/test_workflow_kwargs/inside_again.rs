//! New values for a workflow inside of another one, when it goes on after a request.

use std::sync::Arc;

use agent_framework_testkit::{FakeClient, answer, say, tool};
use agent_framework_workflows::{
    CheckpointStorage as _, InMemoryCheckpointStorage, RunValues, Workflow, WorkflowBuilder,
};
use serde_json::{Value, json};

use super::{
    approve, approving, asking, capturing, chain, executor, fan_out, given_at, go, shared, wrap,
    wrapped, yielded,
};
use crate::agents::LoopAgent;
use crate::helpers::{done, streamed};

fn asks() -> Workflow {
    let build = WorkflowBuilder::new(asking("child-requester"));
    build.name("asks").build().unwrap()
}

#[tokio::test]
async fn test_subworkflow_resume_tools_preserve_child_invocation_kwargs() {
    let parent = outputs_too(&asks());
    let values = json!({"api_key": "secret", "model": "test-model"});
    done(go(&parent).values(shared(values.clone()))).await;
    let run = parent.resume().answer("child-request", "yes".to_owned());
    let run = run.tools([tool("other", &[], |_| String::new())]);
    assert_eq!(yielded(run).await, [values]);
}

/// The same workflow, but its outputs go to the outside.
fn outputs_too(inner: &Workflow) -> Workflow {
    let nested = agent_framework_workflows::SubWorkflow::new("top", inner);
    let nested = nested.direct_output().propagate_requests();
    let build = WorkflowBuilder::new(nested.build().unwrap());
    build.name("nested-cancellation").build().unwrap()
}

/// New values, and what an executor inside gets of them.
fn replacements(wrapper: &str) -> Vec<(Option<RunValues>, Value)> {
    let for_child = shared(json!({"phase": "new"}))
        .with_for("top", "parent", "new")
        .with_for("child-requester", "request", "new");
    vec![
        (Some(for_child), json!({"phase": "new", "request": "new"})),
        (
            Some(RunValues::new().with_for(wrapper, "parent", "new")),
            json!({}),
        ),
        (Some(RunValues::new()), json!({})),
        (None, json!({"phase": "old"})),
    ]
}

#[tokio::test]
async fn test_subworkflow_cancellation_replaces_child_invocation_kwargs() {
    for (is_nested, is_restored) in [(false, false), (true, false), (false, true), (true, true)] {
        for (values, expected) in replacements("top") {
            let storage = Arc::new(InMemoryCheckpointStorage::new());
            let build = || {
                let inner = if is_nested { deeper() } else { asks() };
                outputs_too(&inner)
            };
            let mut parent = build();
            let old = shared(json!({"phase": "old"}));
            let run = go(&parent).values(old);
            done(run.storage(crate::helpers::shared(&storage))).await;
            let mut run = parent.resume();
            if is_restored {
                let last = storage.latest("nested-cancellation").await;
                parent = build();
                run = parent.resume().storage(crate::helpers::shared(&storage));
                run = run.checkpoint(last.unwrap().unwrap().checkpoint_id);
            }
            if let Some(values) = values {
                run = run.values(values);
            }
            let found = yielded(run.cancel(["child-request"])).await;
            assert_eq!(found, [expected], "{is_nested} {is_restored}");
        }
    }
}

/// The question is two workflows deep.
fn deeper() -> Workflow {
    let nested = agent_framework_workflows::SubWorkflow::new("child", &asks());
    let nested = nested.direct_output().propagate_requests();
    let build = WorkflowBuilder::new(nested.build().unwrap());
    build.name("deeper").build().unwrap()
}

#[tokio::test]
async fn test_subworkflow_cancellation_kwargs_reach_downstream_agent() {
    let only_parent = RunValues::new().with_for("child", "parent", "new");
    let cases = [
        (Some(only_parent), json!({})),
        (None, json!({"phase": "old"})),
    ];
    for (values, expected) in cases {
        let agent = capturing("downstream");
        let requester = asking("child-requester");
        let build = WorkflowBuilder::new(&requester).edge(&requester, &agent);
        let parent = wrap("child", &build.build().unwrap());
        done(go(&parent).values(shared(json!({"phase": "old"})))).await;
        let mut run = parent.resume().cancel(["child-request"]);
        if let Some(values) = values {
            run = run.values(values);
        }
        done(run).await;
        assert_eq!(given_at(&agent, 0), expected);
    }
}

#[tokio::test]
async fn test_subworkflow_response_replaces_child_invocation_kwargs() {
    let cases = [
        (Some(json!({"token": "new"})), json!({"token": "new"})),
        (Some(json!({})), json!({})),
        (None, json!({"token": "old"})),
    ];
    for (values, expected) in cases {
        for (is_live, is_nested) in [(false, false), (true, false), (false, true), (true, true)] {
            let agent = approving("agent");
            let mut parent = wrap("child", &chain(&[&agent]));
            if is_nested {
                parent = wrap("middle", &parent);
            }
            done(go(&parent).values(shared(json!({"token": "old"})))).await;
            let mut run = approve(&parent);
            if let Some(values) = &values {
                run = run.values(shared(values.clone()));
            }
            if is_live {
                streamed(run).await;
            } else {
                done(run).await;
            }
            assert_eq!(given_at(&agent, 1), expected);
        }
    }
}

#[tokio::test]
async fn test_subworkflow_response_scopes_parent_routed_kwargs_away_from_child() {
    let (outer, child) = (capturing("parent_agent"), approving("child_agent"));
    let inside = WorkflowBuilder::new(executor(&child, "shared"));
    let inside = inside.build().unwrap();
    let parent = fan_out(&[&executor(&outer, "shared"), &wrapped("nested", &inside)]);
    let only = |text: &str| RunValues::new().with_for("shared", "token", text);
    done(go(&parent).values(only("parent-only"))).await;
    done(approve(&parent).values(only("new-parent-only"))).await;
    assert_eq!(given_at(&child, 0), json!({}));
    assert_eq!(given_at(&child, 1), json!({}));
}

#[tokio::test]
async fn test_subworkflow_response_updates_tool_credentials_for_real_agent() {
    use agent_framework_core::types::FunctionCall;
    use agent_framework_core::{Tool, ToolContext};
    use agent_framework_workflows::Memory;

    let tokens = Memory::<Vec<Value>>::default();
    let own = tokens.clone();
    let write = Tool::with_schema(
        "write",
        "Writes.",
        json!({"type": "object"}),
        move |_: serde_json::Map<String, Value>, context: ToolContext| {
            let token = context.values.json("token").cloned();
            own.with(|all| all.extend(token));
            async { "written" }
        },
    );
    let call = FunctionCall::new("1", "write", "{}").into();
    let client = FakeClient::new([answer(vec![call]), say("done")]);
    let agent = LoopAgent::new("writer", &client, &[write.needs_approval()]);
    let child = WorkflowBuilder::new(&agent).build().unwrap();
    let parent = wrap("child", &child);
    done(go(&parent).values(RunValues::new().with("token", "admin"))).await;
    done(approve(&parent).values(RunValues::new().with("token", "viewer"))).await;
    assert_eq!(tokens.with(|all| all.clone()), ["viewer"]);
}
