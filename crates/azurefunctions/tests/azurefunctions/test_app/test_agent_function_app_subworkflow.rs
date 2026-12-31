use agent_framework_azurefunctions::FunctionApp;
use agent_framework_core::types::Result;
use agent_framework_workflows::{Executor, Workflow, WorkflowBuilder};

use crate::host::{app, functions};
use crate::stage::{Notes, app_of, echo, inside, made, node, pass, single};

fn inner(name: &str, executor: &str) -> Workflow {
    single(name, &node(executor, "InnerAssistant"))
}

/// A step that gives its message to each of these executors.
fn router(name: &str, targets: &[Executor]) -> Workflow {
    let router = pass("router");
    let mut build = WorkflowBuilder::new(&router).name(name);
    for target in targets {
        build = build.edge(&router, target);
    }
    build.build().unwrap()
}

/// A workflow with these executors, each one with the same workflow inside, and with one step of its own.
fn outer(name: &str, inner: &Workflow, ids: &[&str]) -> Workflow {
    let steps: Vec<_> = ids.iter().map(|id| inside(id, inner)).collect();
    router(name, &steps)
}

fn nested() -> FunctionApp {
    app_of(|| outer("outer", &inner("inner", "agent_node"), &["sub"]))
}

fn refused(workflow: Workflow) -> String {
    let mut app = app([]);
    let error = app.add_workflow(made(workflow)).unwrap_err();
    assert_eq!(app.workflows().count(), 0);
    assert_eq!(functions(&app, "orchestrationTrigger"), [""; 0]);
    error.to_string()
}

#[test]
fn test_nested_workflow_registers_both_orchestrations() {
    let app = nested();
    let runs = functions(&app, "orchestrationTrigger");
    assert_eq!(runs, ["dafx-inner", "dafx-outer"]);
    assert_eq!(app.workflows().collect::<Vec<_>>(), ["outer"]);
}

#[test]
fn test_nested_workflow_registers_inner_agent_scoped() {
    let app = nested();
    assert_eq!(functions(&app, "entityTrigger"), ["dafx-inner-agent_node"]);
    let agent = app.agent("inner-agent_node").unwrap();
    assert_eq!(agent.info().name.as_deref(), Some("InnerAssistant"));
}

#[test]
fn test_nested_workflow_routes_only_top_level() {
    let routes = functions(&nested(), "httpTrigger");
    let expected = [
        "health_check",
        "dafx-outer-start",
        "dafx-outer-status",
        "dafx-outer-respond",
    ];
    assert_eq!(routes, expected);
}

#[test]
fn test_shared_subworkflow_registered_once() {
    let app = app_of(|| outer("outer", &inner("inner", "agent_node"), &["sub_a", "sub_b"]));
    let runs = functions(&app, "orchestrationTrigger");
    assert_eq!(runs, ["dafx-inner", "dafx-outer"]);
}

#[test]
fn test_nested_workflow_with_invalid_name_is_rejected() {
    let error = refused(outer("outer", &inner("has space", "agent_node"), &["sub"]));
    assert!(error.contains("Workflow name"), "{error}");
}

#[test]
fn test_different_subworkflow_sharing_a_name_is_rejected() {
    let steps = [
        inside("a", &inner("shared", "agent_node")),
        inside("b", &inner("shared", "other_node")),
    ];
    let error = refused(router("outer", &steps));
    assert!(error.contains("different workflows"), "{error}");
}

/// The second workflow is refused before the app has a part of it.
#[test]
fn test_cross_registration_nested_collision_is_atomic() -> Result<()> {
    let mut app = app([]);
    let first = outer("first", &inner("shared", "agent_node"), &["sub"]);
    app.add_workflow(made(first))?;
    let before = app.functions()?;

    let second = outer("second", &inner("shared", "other_node"), &["sub"]);
    assert!(app.add_workflow(made(second)).is_err());

    assert_eq!(app.functions()?, before);
    assert_eq!(app.workflows().collect::<Vec<_>>(), ["first"]);
    let runs = functions(&app, "orchestrationTrigger");
    assert_eq!(runs, ["dafx-first", "dafx-shared"]);
    assert_eq!(app.agents().count(), 1);
    Ok(())
}

#[test]
fn test_executor_id_with_reserved_separator_is_rejected() {
    let error = refused(single("orders", &echo("bad~id", &Notes::default())));
    assert!(error.contains('~'), "{error}");
}
