//! The settings of a workflow, and which workflows a worker can have together.

use agent_framework_durable::{DurableWorkflow, Tasks};
use agent_framework_workflows::{SubWorkflow, Workflow, WorkflowBuilder};

use crate::bench::{pass, single, sink};

#[test]
fn max_supersteps_defaults_to100() {
    assert_eq!(single("w", &sink("a")).max_iterations(), 100);
}

#[test]
fn max_supersteps_can_be_configured() {
    let build = WorkflowBuilder::new(sink("a")).name("w").max_iterations(3);
    assert_eq!(build.build().unwrap().max_iterations(), 3);
}

fn add(tasks: &mut Tasks, make: fn() -> Workflow, names: &[&str]) {
    let mut workflow = DurableWorkflow::new(move || Ok(make())).unwrap();
    // .NET sees that it is the same object. Here each call makes a new one, so the author says it.
    for name in names {
        workflow = workflow.sharing(*name);
    }
    workflow.register(tasks).unwrap();
}

fn inner() -> Workflow {
    single("SharedSub", &sink("SubStep"))
}

fn outer() -> Workflow {
    let start = pass("ParentStep");
    let inner = SubWorkflow::new("Sub", &inner()).build().unwrap();
    let build = WorkflowBuilder::new(&start).name("Parent");
    build.edge(&start, &inner).build().unwrap()
}

#[test]
fn add_workflow_is_idempotent_for_same_instance() {
    let mut tasks = Tasks::new();
    add(&mut tasks, inner, &[]);
    add(&mut tasks, inner, &["SharedSub"]);
}

#[test]
fn add_workflow_allows_sub_workflow_that_is_also_registered_explicitly() {
    let mut tasks = Tasks::new();
    add(&mut tasks, inner, &[]);
    add(&mut tasks, outer, &["SharedSub"]);
    add(&mut tasks, outer, &["SharedSub", "Parent"]);
    // The other order is right, too.
    let mut tasks = Tasks::new();
    add(&mut tasks, outer, &[]);
    add(&mut tasks, inner, &["SharedSub"]);
}

#[test]
fn add_workflow_throws_when_workflow_is_null_or_unnamed() {
    let unnamed = || WorkflowBuilder::new(sink("Step")).build();
    let workflow = DurableWorkflow::new(unnamed).unwrap();
    let mut tasks = Tasks::new();
    let error = workflow.register(&mut tasks).unwrap_err();
    assert!(error.to_string().contains("explicit name"), "{error}");
}
