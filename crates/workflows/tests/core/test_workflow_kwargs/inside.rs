//! Values for the agents of a workflow inside of another workflow.

use agent_framework_testkit::tool;
use agent_framework_workflows::RunValues;
use serde_json::json;

use super::{capturing, chain, executor, fan_out, given, go, shared, wrap, wrapped, yielded};
use crate::helpers::{done, streamed};

#[tokio::test]
async fn test_subworkflow_kwargs_propagation() {
    let agent = capturing("inner_agent");
    let outer = wrap("subworkflow_executor", &chain(&[&agent]));
    let values = json!({"api_key": "secret123", "endpoint": "https://api.example.com"});
    streamed(go(&outer).values(shared(values.clone()))).await;
    assert_eq!(given(&agent), values);
}

#[tokio::test]
async fn test_subworkflow_tools_propagation() {
    let agent = capturing("inner_agent");
    let outer = wrap("subworkflow_executor", &chain(&[&agent]));
    let client_tool = tool("client_tool", &[], |_| "client result".into());
    streamed(go(&outer).tools([client_tool])).await;
    let requests = agent.requests();
    let tools: Vec<_> = requests[0]
        .options
        .tools
        .iter()
        .map(agent_framework_core::Tool::name)
        .collect();
    assert_eq!(tools, ["client_tool"]);
}

#[tokio::test]
async fn test_subworkflow_kwargs_accessible_via_state() {
    let inner = {
        use agent_framework_workflows::{Context, Executor, WorkflowBuilder};
        let handler = |_: String, ctx: Context<(), serde_json::Value>| async move {
            ctx.output(json!(ctx.values()?.all_json()));
            Ok(())
        };
        let reader = Executor::function("state_reader", handler).unwrap();
        WorkflowBuilder::new(&reader).build().unwrap()
    };
    let nested = agent_framework_workflows::SubWorkflow::new("subworkflow", &inner);
    let nested = nested.direct_output().build().unwrap();
    let outer = agent_framework_workflows::WorkflowBuilder::new(&nested);
    let outer = outer.build().unwrap();
    let values = json!({"my_custom_kwarg": "should_be_propagated", "another_kwarg": 42});
    let run = go(&outer).values(shared(values.clone()));
    assert_eq!(yielded(run).await, [values]);
}

#[tokio::test]
async fn test_nested_subworkflow_kwargs_propagation() {
    let agent = capturing("deeply_nested_agent");
    let middle = wrap("inner_executor", &chain(&[&agent]));
    let outer = wrap("middle_executor", &middle);
    let values = json!({"deep_kwarg": "should_reach_inner"});
    streamed(go(&outer).values(shared(values.clone()))).await;
    assert_eq!(given(&agent), values);
}

#[tokio::test]
async fn test_mixed_kwargs_route_through_subworkflow() {
    let (one, two) = (capturing("inner_agent1"), capturing("inner_agent2"));
    let outer = wrap("subworkflow", &chain(&[&one, &two]));
    let values = shared(json!({"shared": "value", "overridden": "global"}));
    let values = values.with_for("inner_agent2", "overridden", "inner_agent2");
    streamed(go(&outer).values(values)).await;
    let expected = json!({"shared": "value", "overridden": "global"});
    assert_eq!(given(&one), expected);
    let expected = json!({"shared": "value", "overridden": "inner_agent2"});
    assert_eq!(given(&two), expected);
}

#[tokio::test]
async fn test_parent_executor_kwargs_do_not_route_to_same_id_in_subworkflow() {
    let (parent, collision, target) = (
        capturing("parent_agent"),
        capturing("child_collision"),
        capturing("child_target"),
    );
    let (shared, child) = (executor(&collision, "shared"), executor(&target, "child"));
    let build = agent_framework_workflows::WorkflowBuilder::new(&shared);
    let inner = build.edge(&shared, &child).build().unwrap();
    let workflow = fan_out(&[&executor(&parent, "shared"), &wrapped("nested", &inner)]);
    let values = RunValues::new()
        .with_for("shared", "api_key", "parent-only")
        .with_for("child", "api_key", "child-only");
    done(go(&workflow).values(values)).await;
    assert_eq!(given(&parent), json!({"api_key": "parent-only"}));
    assert_eq!(given(&collision), json!({}));
    assert_eq!(given(&target), json!({"api_key": "child-only"}));
}

/// The executor of the inner workflow has the id of an agent inside of it, so the values are for this agent too.
#[tokio::test]
async fn test_transparent_subworkflow_preserves_only_its_own_parent_key() {
    let (own, collision, outer) = (
        capturing("wrapped"),
        capturing("internal_collision"),
        capturing("outer_internal"),
    );
    let (first, second) = (executor(&own, "wrapped"), executor(&collision, "internal"));
    let build = agent_framework_workflows::WorkflowBuilder::new(&first);
    let inner = build.edge(&first, &second).build().unwrap();
    let workflow = fan_out(&[&wrapped("wrapped", &inner), &executor(&outer, "internal")]);
    let values = RunValues::new()
        .with_for("wrapped", "wrapper_only", true)
        .with_for("internal", "outer_only", true);
    done(go(&workflow).values(values)).await;
    assert_eq!(given(&own), json!({"wrapper_only": true}));
    assert_eq!(given(&collision), json!({}));
    assert_eq!(given(&outer), json!({"outer_only": true}));
}

#[tokio::test]
async fn test_transparent_subworkflow_preserves_agent_name_alias() {
    let agent = capturing("wrapped");
    let inside = executor(&agent, "wrapped_executor");
    let build = agent_framework_workflows::WorkflowBuilder::new(&inside);
    let outer = wrap("wrapped", &build.build().unwrap());
    let values = RunValues::new().with_for("wrapped", "wrapper_only", true);
    done(go(&outer).values(values)).await;
    assert_eq!(given(&agent), json!({"wrapper_only": true}));
}

#[tokio::test]
async fn test_real_global_executor_collision_routes_through_subworkflow() {
    let (global, sibling) = (capturing("__global__"), capturing("sibling"));
    let outer = wrap("subworkflow", &chain(&[&global, &sibling]));
    let values = shared(json!({"shared": "G", "overridden": "global"}))
        .with_for("__global__", "special", "A")
        .with_for("__global__", "overridden", "specific");
    done(go(&outer).values(values)).await;
    let expected = json!({"shared": "G", "special": "A", "overridden": "specific"});
    assert_eq!(given(&global), expected);
    let expected = json!({"shared": "G", "overridden": "global"});
    assert_eq!(given(&sibling), expected);
}
