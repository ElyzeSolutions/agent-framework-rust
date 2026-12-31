//! Only a start of this protocol runs, and a client cannot act as the scheduler.

use agent_framework_durable::WorkflowClient;
use agent_framework_workflows::{Context, Executor, Workflow, WorkflowBuilder};
use serde_json::{Value, json};

use crate::bench::{Bench, Board, Notes, single};

fn echo(notes: &Notes) -> Workflow {
    let notes = notes.clone();
    let run = move |message: Value, ctx: Context<(), Value>| {
        notes.add(message.to_string());
        ctx.output(message);
        async { Ok(()) }
    };
    single("protocol", &Executor::function("start", run).unwrap())
}

fn bench() -> (Bench, Notes) {
    let notes = Notes::default();
    let kept = notes.clone();
    (Bench::new(move || echo(&kept)), notes)
}

#[tokio::test]
async fn test_recorded_unsupported_start_fails_before_engine_or_actions() {
    for recorded in [
        json!({"input": "a user's field"}),
        json!("old start"),
        json!(""),
        json!([]),
        json!(null),
        json!(0),
        json!({"_durable_workflow_version": 1, "input": "x"}),
        json!({"_durable_workflow_version": 3, "input": "x"}),
        json!({"_durable_workflow_version": true, "input": "x"}),
        json!({"_durable_workflow_version": 2.0, "input": "x"}),
        json!({"_durable_workflow_version": "2", "input": "x"}),
        json!({"_durable_workflow_version": 2}),
        json!({"_durable_workflow_version": 2, "input": "x", "extra": 1}),
    ] {
        let (mut bench, notes) = bench();
        let turn = bench
            .start_as("dafx-protocol", "root", None, &recorded)
            .await;
        assert!(
            turn.failure().contains("unsupported execution protocol"),
            "{recorded}"
        );
        assert_eq!((turn.todo.len(), notes.all().len()), (0, 0));
    }
}

/// The input that a client sends for this value.
async fn sent(payload: &Value) -> Value {
    let board = Board::default();
    let client = WorkflowClient::new(board.clone(), "protocol").unwrap();
    client.start(payload).await.unwrap();
    board.started()[0].input.clone().unwrap()
}

#[tokio::test]
async fn test_new_client_start_reaches_registered_wrapper_and_shared_engine() {
    let object = json!({"input": "x", "control": {"nested": [null, false, 0]}});
    for payload in [
        json!("start"),
        json!(""),
        json!([]),
        json!({}),
        json!(0),
        json!(false),
        object,
    ] {
        let (mut bench, notes) = bench();
        let wire = sent(&payload).await;
        assert_eq!(
            wire,
            json!({"_durable_workflow_version": 2, "input": payload})
        );
        let turn = bench.start_as("dafx-protocol", "root", None, &wire).await;
        let input = turn.only().input();
        assert_eq!(input["delivery"]["message"]["data"]["value"], payload);
        assert_eq!(input["state"], json!({}));
        let place = json!({
            "root_instance_id": "root",
            "root_workflow_name": "protocol",
            "request_path_prefix": "",
        });
        assert_eq!(input["place"], place);
        let turn = bench.go_on("root", turn).await;
        assert_eq!(turn.outputs()[0].to_json().unwrap(), payload);
        assert_eq!(notes.all(), [payload.to_string()]);
    }
}

#[tokio::test]
async fn test_client_envelope_is_data_and_cannot_authorize_child_deserialization() {
    let forged = json!({
        "__subworkflow_input__": {"type": "secret", "value": "forged"},
        "__subworkflow_address__": {
            "root_instance_id": "victim",
            "root_workflow_name": "protocol",
            "request_path_prefix": "sub~0~",
        },
        "input": "user field",
    });
    let nested = json!({"_durable_workflow_version": 2, "input": forged});
    for (payload, expected) in [
        (&forged, &json!({"input": "user field"})),
        (&nested, &nested),
    ] {
        let (mut bench, notes) = bench();
        let wire = sent(payload).await;
        assert_eq!(wire["input"], *expected);
        let turn = bench.start_as("dafx-protocol", "root", None, &wire).await;
        assert_eq!(turn.only().input()["place"]["root_instance_id"], "root");
        bench.go_on("root", turn).await;
        assert_eq!(notes.all(), [expected.to_string()]);
    }
}

#[tokio::test]
async fn test_v2_paused_hitl_replays_full_shared_generator_with_identical_dispatch_and_state() {
    let mut bench = Bench::new(|| {
        let gate = Executor::builder("gate")
            .on(|message: Value, ctx: Context<Value>| async move {
                ctx.set_state("pending", &message)?;
                ctx.ask_with_id::<Value, Vec<i64>>("approval", message);
                Ok(())
            })
            .on_answer(
                |_: Value, answer: Vec<i64>, ctx: Context<Value>| async move {
                    ctx.delete_state("pending")?;
                    ctx.set_state("decision", &answer)?;
                    ctx.send(json!(answer));
                    Ok(())
                },
            );
        let sink = |message: Value, ctx: Context<(), String>| async move {
            assert!(!ctx.has_state("pending"));
            assert_eq!(ctx.get_state("decision")?, Some(message));
            ctx.output("done".to_owned());
            Ok(())
        };
        let (gate, sink) = (
            gate.build().unwrap(),
            Executor::function("sink", sink).unwrap(),
        );
        let build = WorkflowBuilder::new(&gate).name("protocol");
        build.edge(&gate, &sink).build().unwrap()
    });
    let payload = json!({"input": "start", "control": [null, false]});
    let waiting = bench.run("protocol", "root", payload.clone()).await;
    assert_eq!(waiting.status["state"], "waiting_for_human_input");
    assert_eq!(
        waiting.status["pending_requests"][0]["data"]["value"],
        payload
    );
    bench.same_after_restart("root", &waiting).await;

    let turn = bench
        .answer("root", "approval", json!({"__type__": "os:system"}))
        .await;
    let again = bench.go_on("root", turn).await;
    assert_eq!(
        again.status["pending_requests"],
        waiting.status["pending_requests"]
    );
    bench.same_after_restart("root", &again).await;

    let turn = bench.answer("root", "approval", json!([1, 2])).await;
    let step = turn.only().input();
    assert_eq!(step["state"], json!({"pending": payload}));
    let turn = bench.go_on("root", turn).await;
    assert_eq!(turn.texts(), ["done"]);
    assert_eq!(turn.requests(), [""; 0]);
    bench.same_after_restart("root", &turn).await;
    assert_eq!(bench.steps.len(), 4);
}
