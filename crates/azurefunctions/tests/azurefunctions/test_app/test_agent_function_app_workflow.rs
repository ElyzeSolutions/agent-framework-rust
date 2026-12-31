use std::sync::Arc;

use agent_framework_azurefunctions::{AppSettings, FunctionApp};

use crate::host::{Echo, app, functions};
use crate::stage::{Notes, app_of, chain, echo, echoing, made, node, pass, single};

#[test]
fn test_init_with_workflow_stores_workflow() {
    let app = app_of(echoing("test_workflow"));
    assert_eq!(app.workflows().collect::<Vec<_>>(), ["test_workflow"]);
}

#[test]
fn test_init_with_workflow_registers_agent_entity_by_executor_id() {
    let app = app_of(|| {
        // The id of the executor is not the name of its agent: the conversations have the id.
        single("orders", &node("custom-executor-id", "WorkflowAgent"))
    });

    let name = "dafx-orders-custom-executor-id";
    assert_eq!(functions(&app, "entityTrigger"), [name]);
    let agent = app.agent("orders-custom-executor-id").unwrap();
    assert_eq!(agent.info().name.as_deref(), Some("WorkflowAgent"));
    assert_eq!(app.agents().count(), 1);
}

#[test]
fn test_init_with_workflow_calls_setup_methods() {
    let app = app_of(|| {
        let step = echo("TestExecutor", &Notes::default());
        single("test_workflow", &step)
    });
    let step = "dafx-test_workflow-TestExecutor";
    assert_eq!(functions(&app, "activityTrigger"), [step]);
    let run = "dafx-test_workflow";
    assert_eq!(functions(&app, "orchestrationTrigger"), [run]);
}

#[test]
fn test_init_without_workflow_does_not_call_workflow_setup() {
    let app = app([Echo::named("TestAgent")]);
    assert_eq!(functions(&app, "activityTrigger"), [""; 0]);
    assert_eq!(functions(&app, "orchestrationTrigger"), [""; 0]);
}

#[test]
fn test_init_with_workflow_and_explicit_agent_does_not_raise() {
    let shared = Echo::named("SharedAgent");
    let mut app = app([Arc::clone(&shared)]);
    let inner = agent_framework_workflows::AgentExecutor::new(shared).id("SharedAgent");
    let workflow = single("shared_flow", &inner.build().unwrap());
    app.add_workflow(made(workflow)).unwrap();

    assert!(app.agent("SharedAgent").is_some());
    let names = ["dafx-shared_flow-sharedagent", "dafx-sharedagent"];
    assert_eq!(functions(&app, "entityTrigger"), names);
}

#[test]
fn test_init_with_multiple_workflows_registers_each() {
    let mut app = FunctionApp::new(AppSettings::default());
    for name in ["orders", "billing"] {
        let steps = [pass("router"), echo("end", &Notes::default())];
        app.add_workflow(made(chain(name, &steps))).unwrap();
    }

    assert_eq!(app.workflows().collect::<Vec<_>>(), ["billing", "orders"]);
    let runs = functions(&app, "orchestrationTrigger");
    assert_eq!(runs, ["dafx-billing", "dafx-orders"]);
    let steps = functions(&app, "activityTrigger");
    assert!(steps.contains(&"dafx-billing-router".to_owned()));
    assert!(steps.contains(&"dafx-orders-router".to_owned()));
}

/// Adds a workflow with this name to an app that has `orders`, and gives the error.
fn refused(name: &str) -> String {
    let mut app = app_of(echoing("orders"));
    let before = app.functions().unwrap();
    let workflow = single(name, &pass("other"));
    let error = app.add_workflow(made(workflow)).unwrap_err();
    assert_eq!(app.functions().unwrap(), before);
    error.to_string()
}

#[test]
fn test_init_rejects_duplicate_workflow_name() {
    let error = refused("orders");
    assert!(error.contains("already registered"), "{error}");
}

#[test]
fn test_init_rejects_case_insensitive_duplicate_workflow_name() {
    let error = refused("Orders");
    assert!(error.contains("case-insensitively"), "{error}");
}

#[test]
fn test_init_rejects_auto_generated_workflow_name() {
    let random = "WorkflowBuilder-12345678-1234-1234-1234-123456789abc";
    let long = "x".repeat(64);
    for name in [random, "has space", &long] {
        let error = refused(name);
        assert!(error.contains("Workflow name"), "{error}");
    }
}
