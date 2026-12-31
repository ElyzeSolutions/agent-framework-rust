//! Only the scheduler may say that a run is an inner one. Its input alone proves nothing.

use agent_framework_durable::DurableWorkflow;
use agent_framework_durable::durabletask::task_registry::{ChildOptions, Orchestration};
use agent_framework_durable::names::child_instance_id;
use agent_framework_durable::worker::Tasks;
use agent_framework_workflows::{Context, Executor, SubWorkflow, Workflow, WorkflowBuilder};
use serde_json::{Value, json};

use crate::bench::{Bench, Notes, Todo, child_completed, single};

/// Gives its message back.
fn leaf(notes: &Notes) -> Workflow {
    let notes = notes.clone();
    let echo = move |message: Value, ctx: Context<(), Value>| {
        notes.add(message.to_string());
        ctx.output(message);
        async { Ok(()) }
    };
    single(
        "provenance-leaf",
        &Executor::function("echo", echo).unwrap(),
    )
}

fn bench() -> (Bench, Notes) {
    let notes = Notes::default();
    let kept = notes.clone();
    (Bench::new(move || leaf(&kept)), notes)
}

fn internal(value: &Value) -> Value {
    json!({
        "__subworkflow_input__": value,
        "__subworkflow_address__": {
            "root_instance_id": "root",
            "root_workflow_name": "provenance-root",
            "request_path_prefix": "child~0~",
        },
    })
}

fn data() -> Value {
    json!({"type": "json", "value": "rejected"})
}

fn wrap(input: &Value) -> Value {
    json!({"_durable_workflow_version": 2, "input": input})
}

fn child() -> String {
    child_instance_id("root", "child", 0).unwrap()
}

/// Starts the leaf, and checks that it refuses the input before any executor sees it.
async fn refused(instance: &str, parent: Option<&str>, input: &Value, text: &str) {
    let (mut bench, notes) = bench();
    let turn = bench
        .start_as("dafx-provenance-leaf", instance, parent, &wrap(input))
        .await;
    assert!(turn.failure().contains(text), "{input}: {turn:?}");
    assert!(turn.todo.is_empty());
    assert_eq!(notes.all(), [""; 0]);
}

#[tokio::test]
async fn test_provenance_requires_real_nonblank_parent_string() {
    for parent in [None, Some(""), Some(" \t")] {
        let text = "requires SDK parent instance metadata";
        refused(&child(), parent, &internal(&data()), text).await;
    }
}

#[tokio::test]
async fn test_registered_dt_root_rejects_internal_markers_before_decoding() {
    for parent in [None, Some(""), Some(" \t")] {
        for missing in ["", "__subworkflow_address__", "__subworkflow_input__"] {
            let mut value = internal(&data());
            value.as_object_mut().unwrap().remove(missing);
            // The input can say what it wants.
            value["parent_instance_id"] = json!("root");
            refused(
                &child(),
                parent,
                &value,
                "requires SDK parent instance metadata",
            )
            .await;
        }
    }
}

#[tokio::test]
async fn test_registered_dt_child_rejects_inconsistent_address_before_decoding() {
    let place = "__subworkflow_address__";
    let cases: [fn(&mut Value); 10] = [
        |value| {
            value
                .as_object_mut()
                .unwrap()
                .remove("__subworkflow_address__");
        },
        |value| {
            value
                .as_object_mut()
                .unwrap()
                .remove("__subworkflow_input__");
        },
        |value| value["__subworkflow_address__"] = Value::Null,
        |value| value["__subworkflow_address__"]["root_instance_id"] = json!("unrelated"),
        |value| value["__subworkflow_address__"]["request_path_prefix"] = json!("other~0~"),
        |value| value["__subworkflow_address__"]["request_path_prefix"] = json!(""),
        |value| value["__subworkflow_address__"]["request_path_prefix"] = json!("child~0"),
        |value| value["__subworkflow_address__"]["request_path_prefix"] = json!("child~-1~"),
        |value| value["__subworkflow_address__"]["request_path_prefix"] = json!("child~00~"),
        |value| value["__subworkflow_address__"]["root_workflow_name"] = json!(" "),
    ];
    for change in cases {
        let mut value = internal(&data());
        change(&mut value);
        assert_ne!(value[place], json!({}));
        refused(&child(), Some("root"), &value, "workflow child").await;
    }
}

#[tokio::test]
async fn test_registered_dt_metadata_must_match_immediate_parent_and_current_child() {
    let other = child_instance_id("root", "other", 0).unwrap();
    let grand = child_instance_id(&child(), "grand", 0).unwrap();
    for (parent, instance) in [("unrelated", child()), ("root", other), ("root", grand)] {
        let text = "does not match SDK instance metadata";
        refused(&instance, Some(parent), &internal(&data()), text).await;
    }
}

#[tokio::test]
async fn test_registered_dt_plain_json_and_nested_markers_are_application_data() {
    for parent in [None, Some("native-parent")] {
        let (mut bench, notes) = bench();
        let nested = internal(&json!({"ordinary": [false, null, "世界"]}));
        let value = json!({"business": [nested], "parent_instance_id": "application"});
        let (name, instance) = ("dafx-provenance-leaf", "arbitrary::native~id");
        let turn = bench.start_as(name, instance, parent, &wrap(&value)).await;
        let input = turn.only().input();
        assert_eq!(input["place"]["root_instance_id"], instance);
        assert_eq!(input["place"]["request_path_prefix"], "");
        let turn = bench.go_on(instance, turn).await;
        assert_eq!(turn.outputs()[0].to_json().unwrap(), value);
        assert_eq!(notes.all(), [value.to_string()]);
    }
}

/// An inner workflow inside of an inner one, with names that are no simple words.
fn tree(notes: &Notes) -> Workflow {
    let grand = SubWorkflow::new("grand hop", &leaf(notes)).direct_output();
    let middle = single("provenance-middle", &grand.build().unwrap());
    let child = SubWorkflow::new("sub:: 世界", &middle)
        .direct_output()
        .build()
        .unwrap();
    let seed = Executor::function("seed", |message: Value, ctx: Context<Value>| {
        ctx.send(json!({"typed": message["value"]}));
        async { Ok(()) }
    });
    let seed = seed.unwrap();
    let build = WorkflowBuilder::new(&seed).name("provenance-root");
    build
        .output_from([&child])
        .edge(&seed, &child)
        .build()
        .unwrap()
}

#[tokio::test]
async fn test_registered_dt_child_and_grandchild_use_real_parent_history_and_typed_values() {
    let notes = Notes::default();
    let kept = notes.clone();
    let mut bench = Bench::new(move || tree(&kept));
    let root = "root::native~世界";
    let start = bench
        .start("provenance-root", root, json!({"value": "trusted"}))
        .await;
    let turn = bench.step(root, start.only()).await;
    let Todo::Child {
        name,
        instance: child,
        input,
        ..
    } = turn.only()
    else {
        panic!("an inner run: {turn:?}");
    };
    assert_eq!(*child, child_instance_id(root, "sub:: 世界", 0).unwrap());
    let middle = bench.start_as(name, child, Some(root), input).await;
    let Todo::Child {
        name,
        instance: grand,
        input,
        ..
    } = middle.only()
    else {
        panic!("an inner run: {middle:?}");
    };
    assert_eq!(*grand, child_instance_id(child, "grand hop", 0).unwrap());
    let last = bench.start_as(name, grand, Some(child), input).await;
    let expected = json!({
        "root_instance_id": root,
        "root_workflow_name": "provenance-root",
        "request_path_prefix": "sub:: 世界~0~grand hop~0~",
    });
    assert_eq!(last.only().input()["place"], expected);
    assert_eq!(notes.all(), [""; 0]);
    let end = bench.go_on(root, turn.clone()).await;
    let output = json!({"typed": "trusted"});
    assert_eq!(end.outputs()[0].to_json().unwrap(), output);
    assert_eq!(notes.all(), [output.to_string()]);
    bench.same_after_restart(root, &end).await;
    assert_eq!(notes.all().len(), 1);
}

/// The leaf beside plain orchestrations.
fn with_plain(notes: &Notes) -> Bench {
    let mut tasks = Tasks::new();
    let kept = notes.clone();
    let workflow = DurableWorkflow::new(move || Ok(leaf(&kept))).unwrap();
    workflow.register(&mut tasks).unwrap();
    tasks
        .orchestration("native", "", [], |_, input| Ok(input))
        .unwrap();
    let parent = |context: &mut Orchestration<'_, '_>, input: Value| {
        let options = ChildOptions {
            instance_id: Some("native-chosen-child".to_owned()),
            input: Some(wrap(&input).to_string()),
            ..ChildOptions::default()
        };
        context.call_child("dafx-provenance-leaf", &options, None)
    };
    tasks
        .orchestration("native_parent", "", [], parent)
        .unwrap();
    Bench::of(tasks)
}

#[tokio::test]
async fn test_registered_dt_native_orchestrator_keeps_its_unwrapped_input_contract() {
    let mut bench = with_plain(&Notes::default());
    let value = json!({"ordinary": true, "__subworkflow_input__": {"business": 1}});
    let turn = bench.start_as("native", "native-id", None, &value).await;
    assert_eq!(turn.end, Some(crate::bench::End::Completed(value)));
}

#[tokio::test]
async fn test_registered_native_dt_parent_can_call_generated_workflow_with_plain_application_json()
{
    let notes = Notes::default();
    let mut bench = with_plain(&notes);
    let value = json!({"business": [false, null, "世界"], "parent_instance_id": "just data"});
    let parent = bench
        .start_as("native_parent", "native-root", None, &value)
        .await;
    let Todo::Child {
        id,
        name,
        instance,
        input,
    } = parent.only()
    else {
        panic!("an inner run: {parent:?}");
    };
    assert_eq!(instance, "native-chosen-child");
    let start = bench
        .start_as(name, instance, Some("native-root"), input)
        .await;
    let end = bench.go_on(instance, start).await;
    assert_eq!(end.outputs()[0].to_json().unwrap(), value);
    let Some(crate::bench::End::Completed(outputs)) = end.end else {
        panic!("the run must complete");
    };
    let done = child_completed(*id, &outputs);
    let turn = bench.feed("native-root", vec![done]).await;
    assert_eq!(turn.end, Some(crate::bench::End::Completed(outputs)));
    assert_eq!(notes.all(), [value.to_string()]);
}
