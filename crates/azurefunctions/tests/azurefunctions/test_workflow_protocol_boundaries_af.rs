//! Only a start of this protocol runs, and a caller cannot act as the scheduler.

use agent_framework_azurefunctions::{RoutePrefix, WorkflowLinks};
use agent_framework_durable::workflow::WorkflowPlace;
use agent_framework_workflows::{Context, DataType, Executor, Workflow, WorkflowData};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::stage::{Notes, Stage, Todo, chain, child, echo, single, stage, start};

const NAME: &str = "protocol";
const RUN: &str = "dafx-protocol";
const VERSION: &str = "_durable_workflow_version";

fn host() -> (Stage, Notes) {
    let notes = Notes::default();
    let kept = notes.clone();
    (stage(move || single(NAME, &echo("start", &kept))), notes)
}

fn control() -> Value {
    json!({"nested": [null, false, 0], "type": "business"})
}

fn forged() -> Value {
    json!({
        "__subworkflow_input__": {"type": "secret", "value": "forged"},
        "__subworkflow_address__": {
            "root_instance_id": "victim",
            "root_workflow_name": NAME,
            "request_path_prefix": "sub~0~",
        },
        "input": "user field",
        "control": control(),
    })
}

fn place() -> Value {
    json!({"root_instance_id": "root", "root_workflow_name": NAME, "request_path_prefix": ""})
}

#[tokio::test]
async fn test_recorded_unsupported_start_fails_before_shared_engine_or_actions() {
    for recorded in [
        json!({"input": "a user's field"}),
        json!("old start"),
        json!(""),
        json!([]),
        json!({}),
        json!(null),
        forged(),
        json!({VERSION: 1, "input": "old"}),
        json!({VERSION: true, "input": "old"}),
        json!({VERSION: false, "input": "old"}),
        json!({VERSION: 2.0, "input": "old"}),
        json!({VERSION: "2", "input": "old"}),
        json!({VERSION: 2}),
        json!({VERSION: 2, "input": "old", "extra": null}),
    ] {
        let (host, notes) = host();
        host.begin(RUN, "root", None, &recorded).await;
        let failure = host.failure("root");
        let text = "unsupported execution protocol";
        assert!(failure.contains(text), "{recorded}: {failure}");
        assert_eq!(host.waiting(), []);
        assert_eq!(notes.all(), [Value::Null; 0]);
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct TypedInput {
    input: String,
    control: Value,
}

impl WorkflowData for TypedInput {
    fn data_type() -> DataType {
        DataType::named("typed_input")
    }
}

/// Notes a message of the Rust type, and gives it as an output.
fn typed(id: &str, notes: &Notes) -> Executor {
    let notes = notes.clone();
    let run = move |message: TypedInput, ctx: Context<(), TypedInput>| {
        notes.add(message.input.clone());
        ctx.output(message);
        async { Ok(()) }
    };
    Executor::function(id, run).unwrap()
}

/// Starts the run `root` over the route.
async fn send(host: &Stage, workflow: &str, payload: &Value) {
    let request = start(workflow, payload.to_string()).with_query("runId", "root");
    assert_eq!(host.start(workflow, &request).await.status, 202);
}

#[tokio::test]
async fn test_new_route_start_reaches_registered_wrapper_and_shared_engine() {
    let object = json!({"input": "user field", "control": control()});
    for (payload, is_typed) in [
        (json!("start"), false),
        (json!(""), false),
        (json!([]), false),
        (json!({}), false),
        (Value::Null, false),
        (object.clone(), false),
        (object, true),
    ] {
        let (mut host, notes) = host();
        if is_typed {
            let kept = notes.clone();
            host = stage(move || single(NAME, &typed("start", &kept)));
        }
        send(&host, NAME, &payload).await;
        let wire = json!({VERSION: 2, "input": payload});
        assert_eq!(host.log().started[0].input, Some(wire));
        let [step @ Todo::Step { .. }] = &*host.waiting() else {
            panic!("one step");
        };
        assert_eq!(step.name(), "dafx-protocol-start");
        let input = step.input();
        assert_eq!(input["delivery"]["message"]["data"]["value"], payload);
        assert_eq!(input["state"], json!({}));
        assert_eq!(input["place"], place());

        host.work().await;

        assert_eq!(host.outputs("root"), std::slice::from_ref(&payload));
        let seen = if is_typed {
            payload["input"].clone()
        } else {
            payload
        };
        assert_eq!(notes.all(), [seen]);
        // The host has room for only 16 KB in a status, so it has no events.
        for (_, status) in host.log().statuses {
            assert_eq!(status.get("events"), None);
        }
    }
}

/// Python reads these signs as numbers. They have no form in JSON, so such a body is a mistake and no text.
#[tokio::test]
async fn test_new_route_rejects_invalid_json_before_scheduling() {
    for body in [
        r#"{"value": NaN}"#,
        "[Infinity]",
        r#"{"a": "NaN", "b": [-Infinity]}"#,
        "1e999",
        "NaN",
    ] {
        let (host, _) = host();
        let reply = host.start(NAME, &start(NAME, body)).await;
        assert_eq!(reply.status, 400, "{body}");
        let text = "strict JSON with string keys and finite numbers";
        assert!(reply.body.contains(text), "{}", reply.body);
        assert_eq!(host.log().started.len(), 0);
    }
}

#[tokio::test]
async fn test_route_envelope_is_data_and_cannot_authorize_child_deserialization() {
    let nested = json!({VERSION: 2, "input": forged()});
    let safe = json!({"input": "user field", "control": control()});
    for (payload, expected) in [(forged(), safe), (nested.clone(), nested)] {
        let (host, notes) = host();
        send(&host, NAME, &payload).await;
        let wire = json!({VERSION: 2, "input": expected});
        assert_eq!(host.log().started[0].input, Some(wire));
        assert_eq!(host.waiting()[0].input()["place"], place());
        host.work().await;
        assert_eq!(notes.all(), [expected]);
        assert_eq!(host.log().steps.len(), 1);
    }
}

/// A step that makes the typed value, an inner workflow that takes it, and a step after it.
fn parent(notes: &Notes) -> Workflow {
    let source = |message: Value, ctx: Context<TypedInput>| async move {
        ctx.send(serde_json::from_value(message)?);
        Ok(())
    };
    let source = Executor::function("source", source).unwrap();
    let inner = single("inner", &typed("leaf", notes));
    let inner = agent_framework_workflows::SubWorkflow::new("child", &inner);
    let sink = |_: TypedInput, ctx: Context<(), Value>| {
        ctx.output(json!("done"));
        async { Ok(()) }
    };
    let sink = Executor::function("sink", sink).unwrap();
    chain("parent", &[source, inner.build().unwrap(), sink])
}

#[tokio::test]
async fn test_parent_dispatch_wraps_typed_child_input_and_registered_child_keeps_root_route() {
    let notes = Notes::default();
    let kept = notes.clone();
    let host = stage(move || parent(&kept));
    let payload = json!({"input": "nested typed input", "control": control()});
    send(&host, "parent", &payload).await;
    assert!(host.step().await);

    let below = child("root", "child", 0);
    let inner_place = json!({
        "root_instance_id": "root",
        "root_workflow_name": "parent",
        "request_path_prefix": "child~0~",
    });
    let [
        Todo::Child {
            name,
            instance,
            input,
            ..
        },
    ] = &*host.waiting()
    else {
        panic!("one inner run");
    };
    assert_eq!((name.as_str(), instance), ("dafx-inner", &below));
    let data = json!({
        "__subworkflow_input__": {"type": "typed_input", "value": payload},
        "__subworkflow_address__": inner_place,
    });
    assert_eq!(*input, json!({VERSION: 2, "input": data}));

    host.work().await;

    assert_eq!(host.outputs("root"), [json!("done")]);
    assert_eq!(notes.all(), [json!("nested typed input")]);
    let steps = host.log().steps;
    let names: Vec<&str> = steps.iter().map(|(name, _)| name.as_str()).collect();
    let expected = ["dafx-parent-source", "dafx-inner-leaf", "dafx-parent-sink"];
    assert_eq!(names, expected);
    assert_eq!(steps[1].1["place"], inner_place);
    assert_eq!(steps[2].1["delivery"]["sources"], json!(["child"]));
    let place: WorkflowPlace = serde_json::from_value(inner_place).unwrap();
    let links = WorkflowLinks::of(&place).with_prefix(RoutePrefix::default());
    assert_eq!(
        links
            .with_base_url("https://example.test")
            .respond("approval")
            .unwrap(),
        "https://example.test/api/workflow/parent/respond/root/child~0~approval"
    );
}

/// Keeps its message in the shared state while a person decides.
fn paused() -> Workflow {
    let gate = Executor::builder("gate")
        .on(|message: Value, ctx: Context<Value>| async move {
            ctx.set_state("pending", &message)?;
            ctx.ask_with_id::<Value, TypedInput>("approval", message);
            Ok(())
        })
        .on_answer(
            |question: Value, answer: TypedInput, ctx: Context<Value>| async move {
                assert_eq!(ctx.get_state("pending")?, Some(question));
                ctx.delete_state("pending")?;
                ctx.set_state("decision", &answer)?;
                ctx.send(json!(answer));
                Ok(())
            },
        );
    let sink = |message: Value, ctx: Context<(), Value>| async move {
        assert!(!ctx.has_state("pending"));
        assert_eq!(ctx.get_state("decision")?, Some(message));
        ctx.output(json!("done"));
        Ok(())
    };
    let sink = Executor::function("sink", sink).unwrap();
    chain(NAME, &[gate.build().unwrap(), sink])
}

#[tokio::test]
async fn test_v2_paused_hitl_replays_full_shared_generator_with_identical_dispatch_and_state() {
    let host = stage(paused);
    let payload = json!({"input": "start", "control": control()});
    let answer = json!({"input": "approved", "control": control()});
    send(&host, NAME, &payload).await;
    host.work().await;
    let first = host.root(NAME).await;
    assert_eq!(first["customStatus"]["state"], "waiting_for_human_input");
    let question = &first["pendingHumanInputRequests"][0];
    assert_eq!(question["requestData"], payload);

    // Each time, a program without a memory reads the whole history and gives the same status.
    let check = async || {
        let shown = host.state_of("root").unwrap().status;
        assert_eq!(host.cold("root").await.1, shown);
    };
    check().await;
    let code = host
        .reply(NAME, "approval", &json!({"__type__": "a:b"}))
        .await;
    assert_eq!(code, 200);
    assert_eq!(host.root(NAME).await, first);
    check().await;
    assert_eq!(host.reply(NAME, "approval", &answer).await, 200);
    check().await;

    assert_eq!(host.outputs("root"), [json!("done")]);
    let log = host.log();
    let state = |number: usize| &log.steps[number].1["state"];
    assert_eq!(log.steps.len(), 4);
    assert_eq!(*state(0), json!({}));
    assert_eq!(*state(1), json!({"pending": payload}));
    assert_eq!(*state(2), json!({"pending": payload}));
    assert_eq!(*state(3), json!({"decision": answer}));
    let shown = host.root(NAME).await;
    assert_eq!(shown.get("pendingHumanInputRequests"), None);
}
