use agent_framework_workflows::{
    Any, Context, DataType, Executor, RunnerContext, WorkflowBuilder, WorkflowData, WorkflowEvent,
};
use serde_json::Value;

use crate::helpers::{execute, named};
use crate::logs::logs_of;

/// The events of a handler that emits an own event with this name, and the log lines.
fn emitted(name: &'static str) -> (Vec<WorkflowEvent>, String) {
    let executor = Executor::function("exec", move |_: String, ctx: Context| async move {
        ctx.emit(name, "payload".to_owned());
        Ok(())
    })
    .unwrap();
    let context = RunnerContext::new();
    let work = execute(&executor, "text".to_owned(), &context);
    let (result, logs) = logs_of(|| futures_util::FutureExt::now_or_never(work));
    result.unwrap().unwrap();
    let mut events = context.take_events();
    events.retain(|event| !event.name().starts_with("executor_"));
    (events, logs.join("\n"))
}

fn check_refused(name: &'static str, purpose: &str) {
    let (events, logs) = emitted(name);
    let [WorkflowEvent::Warning { message, .. }] = &*events else {
        panic!("{events:?}");
    };
    assert!(
        message.contains(&format!("reserved for {purpose}")),
        "{message}"
    );
    assert!(!message.contains("payload"));
    assert!(logs.contains("attempted to emit") && logs.contains(name));
}

#[test]
fn test_executor_cannot_emit_framework_lifecycle_event() {
    for name in ["status", "started", "failed"] {
        check_refused(name, "framework lifecycle notifications");
    }
}

#[test]
fn test_executor_cannot_emit_output_selection_events() {
    for name in ["output", "intermediate"] {
        check_refused(name, "`Context::output`");
    }
}

#[test]
fn test_executor_emits_normal_event() {
    let (events, _) = emitted("test_event");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].name(), "test_event");
}

fn emitting() -> Executor {
    let handler = |text: String, ctx: Context| async move {
        ctx.emit("test_event", text);
        Ok(())
    };
    Executor::function("exec2", handler).unwrap()
}

fn sending() -> Executor {
    let handler = |_: String, ctx: Context<String>| async move {
        ctx.send("world".to_owned());
        Ok(())
    };
    Executor::function("exec1", handler).unwrap()
}

const NONE: [DataType; 0] = [];

fn text() -> DataType {
    String::data_type()
}

#[tokio::test]
async fn test_workflow_context_type_annotations_no_parameter() {
    let one = emitting();
    assert_eq!(one.input_types(), [text()]);
    assert_eq!(one.output_types(), NONE);
    assert_eq!(one.workflow_output_types(), NONE);
    let workflow = WorkflowBuilder::new(&one).build().unwrap();
    let result = workflow.run("hello".to_owned()).await.unwrap();
    assert_eq!(named(result.events(), "test_event").len(), 1);
}

#[tokio::test]
async fn test_workflow_context_type_annotations_message_type_parameter() {
    let (one, two) = (sending(), emitting());
    assert_eq!(one.input_types(), [text()]);
    assert_eq!(one.output_types(), [text()]);
    assert_eq!(one.workflow_output_types(), NONE);
    assert_eq!(two.output_types(), NONE);
    let workflow = WorkflowBuilder::new(&one).edge(&one, &two).build().unwrap();
    let result = workflow.run("hello".to_owned()).await.unwrap();
    let events = named(result.events(), "test_event");
    assert_eq!(events.len(), 1);
    let data: String = events[0].data().unwrap().get().unwrap();
    assert_eq!(data, "world");
}

#[tokio::test]
async fn test_workflow_context_type_annotations_message_and_output_type_parameters() {
    let one = sending();
    let handler = |text: String, ctx: Context<(), String>| async move {
        ctx.output(text);
        Ok(())
    };
    let two = Executor::function("exec2", handler).unwrap();
    assert_eq!(two.input_types(), [text()]);
    assert_eq!(two.output_types(), NONE);
    assert_eq!(two.workflow_output_types(), [text()]);
    let workflow = WorkflowBuilder::new(&one).edge(&one, &two).build().unwrap();
    let result = workflow.run("hello".to_owned()).await.unwrap();
    assert_eq!(result.outputs::<String>(), ["world"]);
}

#[tokio::test]
async fn test_workflow_context_type_annotations_any() {
    let one = Executor::function("exec1", |_: String, ctx: Context<Value>| async move {
        ctx.send(Value::from(123));
        Ok(())
    })
    .unwrap();
    assert_eq!(one.input_types(), [text()]);
    assert_eq!(one.output_types(), [DataType::Any]);
    // `Any` takes each type without a way through JSON.
    let two = Executor::function("exec2", |_: i64, ctx: Context<Any, Any>| async move {
        ctx.send(456_i64);
        ctx.output(2.5_f64);
        Ok(())
    })
    .unwrap();
    assert_eq!(two.input_types(), [i64::data_type()]);
    assert_eq!(two.output_types(), [DataType::Any]);
    assert_eq!(two.workflow_output_types(), [DataType::Any]);
    let workflow = WorkflowBuilder::new(&one).edge(&one, &two).build().unwrap();
    let result = workflow.run("hello".to_owned()).await.unwrap();
    assert_eq!(result.outputs::<f64>(), [2.5]);
}
