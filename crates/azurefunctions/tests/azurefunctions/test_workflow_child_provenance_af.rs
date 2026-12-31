//! Only the host may say that a run is an inner one. Its input alone proves nothing.

use agent_framework_durable::durabletask::task_registry::{ChildOptions, Orchestration};
use agent_framework_workflows::{Context, Executor, Workflow, WorkflowBuilder};
use serde_json::{Value, json};

use crate::stage::{Notes, Stage, Todo, app_of, child, echo, inside, single, stage};

const LEAF: &str = "dafx-provenance-leaf";

fn leaf(notes: &Notes) -> Workflow {
    single("provenance-leaf", &echo("echo", notes))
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

fn rejected() -> Value {
    internal(&json!({"type": "json", "value": "rejected"}))
}

fn wrap(input: &Value) -> Value {
    json!({"_durable_workflow_version": 2, "input": input})
}

/// The leaf refuses this start before one of its executors sees something.
async fn refused(id: &str, parent: Option<&str>, input: &Value, text: &str) {
    let notes = Notes::default();
    let kept = notes.clone();
    let host = stage(move || leaf(&kept));
    host.begin(LEAF, id, parent, &wrap(input)).await;
    let failure = host.failure(id);
    assert!(failure.contains(text), "{input}: {failure}");
    assert_eq!(host.waiting(), []);
    assert_eq!(notes.all(), [Value::Null; 0]);
}

#[tokio::test]
async fn test_registered_af_root_rejects_before_pickle_or_sdk_custom_decoding() {
    for parent in [None, Some(""), Some(" \t")] {
        for missing in ["", "__subworkflow_address__", "__subworkflow_input__"] {
            let mut value = rejected();
            value.as_object_mut().unwrap().remove(missing);
            // The input can say what it wants.
            value["parent_instance_id"] = json!("root");
            let text = "requires SDK parent instance metadata";
            refused(&child("root", "child", 0), parent, &value, text).await;
        }
    }
}

#[tokio::test]
async fn test_registered_af_child_rejects_inconsistent_address_before_decoding() {
    let address = "__subworkflow_address__";
    let mut wrong = Vec::new();
    for name in [address, "__subworkflow_input__"] {
        let mut value = rejected();
        value.as_object_mut().unwrap().remove(name);
        wrong.push(value);
    }
    let mut value = rejected();
    value[address] = Value::Null;
    wrong.push(value);
    for (field, text) in [
        ("root_instance_id", "unrelated"),
        ("request_path_prefix", "other~0~"),
        ("request_path_prefix", ""),
        ("request_path_prefix", "child~0"),
        ("request_path_prefix", "child~-1~"),
        ("request_path_prefix", "child~00~"),
        ("root_workflow_name", " "),
    ] {
        let mut value = rejected();
        value[address][field] = json!(text);
        wrong.push(value);
    }
    for value in wrong {
        let id = child("root", "child", 0);
        refused(&id, Some("root"), &value, "workflow child").await;
    }
}

#[tokio::test]
async fn test_registered_af_metadata_must_match_immediate_parent_and_current_child() {
    let own = child("root", "child", 0);
    let (other, grand) = (child("root", "other", 0), child(&own, "grand", 0));
    for (parent, id) in [("unrelated", own), ("root", other), ("root", grand)] {
        let text = "does not match SDK instance metadata";
        refused(&id, Some(parent), &rejected(), text).await;
    }
}

#[tokio::test]
async fn test_registered_af_plain_json_keeps_nested_markers_and_sdk_metadata_as_data() {
    for parent in [None, Some("native-parent")] {
        let notes = Notes::default();
        let kept = notes.clone();
        let host = stage(move || leaf(&kept));
        let nested = internal(&json!({"ordinary": [false, null, "世界"]}));
        let class = json!({"__class__": "A", "__module__": "b", "__data__": {"value": 7}});
        let value = json!({"business": [nested], "sdk": class});
        let id = "arbitrary::native~id";
        host.begin(LEAF, id, parent, &wrap(&value)).await;
        let place = host.waiting()[0].input()["place"].clone();
        assert_eq!(place["root_instance_id"], id);
        assert_eq!(place["request_path_prefix"], "");
        host.work().await;
        assert_eq!(host.outputs(id), std::slice::from_ref(&value));
        assert_eq!(notes.all(), [value]);
    }
}

/// An inner workflow inside of an inner one, with names that are no simple words.
fn tree(notes: &Notes) -> Workflow {
    let middle = single("provenance-middle", &inside("grand hop", &leaf(notes)));
    let child = inside("sub:: 世界", &middle);
    let seed = Executor::function("seed", |message: Value, ctx: Context<Value>| {
        ctx.send(json!({"typed": message["value"]}));
        async { Ok(()) }
    });
    let seed = seed.unwrap();
    let build = WorkflowBuilder::new(&seed).name("provenance-root");
    let build = build.output_from([&child]).edge(&seed, &child);
    build.build().unwrap()
}

#[tokio::test]
async fn test_registered_af_child_and_grandchild_preserve_typed_checkpoint_values() {
    let notes = Notes::default();
    let kept = notes.clone();
    let host = stage(move || tree(&kept));
    let root = "root::native~世界";
    let input = wrap(&json!({"value": "trusted"}));
    host.begin("dafx-provenance-root", root, None, &input).await;
    // The first step, the inner run and the one inside of it.
    for _ in 0..3 {
        assert!(host.step().await);
    }
    let first = child(root, "sub:: 世界", 0);
    let second = child(&first, "grand hop", 0);
    for (id, parent) in [(&first, root), (&second, first.as_str())] {
        let state = host.state_of(id).unwrap();
        assert_eq!(state.parent.as_deref(), Some(parent));
    }
    let [step @ Todo::Step { .. }] = &*host.waiting() else {
        panic!("one step: {:?}", host.waiting());
    };
    let place = json!({
        "root_instance_id": root,
        "root_workflow_name": "provenance-root",
        "request_path_prefix": "sub:: 世界~0~grand hop~0~",
    });
    assert_eq!(step.input()["place"], place);
    assert_eq!(notes.all(), [Value::Null; 0]);

    host.work().await;

    let output = json!({"typed": "trusted"});
    assert_eq!(host.outputs(root), std::slice::from_ref(&output));
    host.cold(root).await;
    assert_eq!(notes.all(), [output]);
}

/// The leaf beside plain orchestrations of the program.
fn with_plain(notes: &Notes) -> Stage {
    let kept = notes.clone();
    let mut app = app_of(move || leaf(&kept));
    let native = |_: &mut Orchestration<'_, '_>, input: Value| Ok(input);
    app.tasks()
        .orchestration("native-input", "", [], native)
        .unwrap();
    let parent = |context: &mut Orchestration<'_, '_>, input: Value| {
        let options = ChildOptions {
            instance_id: Some("native-chosen-child".to_owned()),
            input: Some(wrap(&input).to_string()),
            ..ChildOptions::default()
        };
        context.call_child(LEAF, &options, None)
    };
    app.tasks()
        .orchestration("native-parent", "", [], parent)
        .unwrap();
    Stage::new(app)
}

#[tokio::test]
async fn test_core_sdk_decoder_remains_active_for_unrelated_native_registration() {
    let host = with_plain(&Notes::default());
    let value = json!({"ordinary": true, "__subworkflow_input__": {"business": 1}});
    host.begin("native-input", "native-id", None, &value).await;
    let state = host.state_of("native-id").unwrap();
    assert_eq!(state.output, Some(value));
}

#[tokio::test]
async fn test_registered_native_af_parent_can_call_generated_workflow_with_plain_application_json()
{
    let notes = Notes::default();
    let host = with_plain(&notes);
    let value = json!({"business": [false, null, "世界"], "parent_instance_id": "just data"});
    host.begin("native-parent", "native-root", None, &value)
        .await;
    host.work().await;
    assert_eq!(
        host.outputs("native-chosen-child"),
        std::slice::from_ref(&value)
    );
    assert_eq!(host.outputs("native-root"), std::slice::from_ref(&value));
    assert_eq!(notes.all(), [value]);
}
