//! A worker that reads the history again finds the same place in the run.

use agent_framework_core::types::Content;
use agent_framework_durable::names::child_instance_id;
use agent_framework_testkit::{FakeClient, answer, say};
use agent_framework_workflows::{Context, Executor, SubWorkflow, Workflow, WorkflowBuilder};
use serde_json::{Value, json};

use crate::bench::{Bench, Family, Notes, node, pass, permission, single};

/// Asks for a number with its own id.
fn gate(id: &'static str, notes: &Notes) -> Executor {
    let notes = notes.clone();
    let gate = Executor::builder(id)
        .on(move |_: String, ctx: Context<(), Value>| {
            ctx.ask_with_id::<String, i64>(id, "decision".to_owned());
            async { Ok(()) }
        })
        .on_answer(move |_: String, answer: i64, ctx: Context<(), Value>| {
            notes.add(format!("{id}={answer}"));
            ctx.output(json!({ id: answer }));
            async { Ok(()) }
        });
    gate.build().unwrap()
}

/// Two questions at the same time. In the mixed form an inner workflow asks the second one.
fn graph(is_mixed: bool, notes: &Notes) -> Workflow {
    let (seed, first, second) = (pass("seed"), gate("a", notes), gate("b", notes));
    let second = if is_mixed {
        let sub = SubWorkflow::new("sub", &single("audit-inner", &second));
        sub.propagate_requests().direct_output().build().unwrap()
    } else {
        second
    };
    let build = WorkflowBuilder::new(&seed)
        .name("audit")
        .output_from([&first, &second]);
    build.fan_out(&seed, [&first, &second]).build().unwrap()
}

fn bench(is_mixed: bool) -> (Bench, Notes) {
    let notes = Notes::default();
    let kept = notes.clone();
    (Bench::new(move || graph(is_mixed, &kept)), notes)
}

#[tokio::test]
async fn test_constructed_sibling_histories_replay_exact_registered_results() {
    for wrong in [json!("invalid"), json!({"__type__": "builtins:int"})] {
        // Each turn of the family also runs a worker that starts with the whole history.
        let (bench, notes) = bench(false);
        let mut family = Family::start(bench, "audit").await;
        for executor in ["seed", "a", "b"] {
            family.complete("root", executor).await;
        }
        assert_eq!(family.pending().await, ["a", "b"]);
        let asked = family.root().status["pending_requests"].clone();
        family.reply("a", wrong).await;
        assert_eq!(family.root().status["pending_requests"], asked);
        family.complete("root", "a").await;
        assert_eq!((family.open("root").len(), notes.all().len()), (0, 0));
        assert_eq!(family.root().status["pending_requests"], asked);
        family.reply("b", json!(22)).await;
        family.complete("root", "b").await;
        assert_eq!(family.pending().await, ["a"]);
        family.reply("a", json!(11)).await;
        family.complete("root", "a").await;
        let outputs = family.root().outputs();
        let outputs: Vec<Value> = outputs.iter().map(|one| one.to_json().unwrap()).collect();
        assert_eq!(outputs, [json!({"b": 22}), json!({"a": 11})]);
        assert_eq!(notes.all(), ["b=22", "a=11"]);
        let steps = ["seed", "a", "b", "a", "b", "a"].map(|step| format!("dafx-audit-{step}"));
        assert_eq!(family.bench.steps, steps);
    }
}

#[tokio::test]
async fn test_service_shaped_replay_rebuilds_local_and_active_child_status_snapshot() {
    let (bench, _) = bench(true);
    let mut family = Family::start(bench, "audit").await;
    let child = child_instance_id("root", "sub", 0).unwrap();
    family.complete("root", "seed").await;
    assert_eq!(*family.shown(), json!({"sub": {"0": child}}));
    family.complete("root", "a").await;
    family.complete(&child, "b").await;
    assert_eq!(family.turn(&child).requests(), ["b"]);
    let root = family.root();
    assert_eq!(root.status["state"], "waiting_for_human_input");
    assert_eq!(
        (root.requests(), family.shown()),
        (vec!["a"], &json!({"sub": {"0": child}}))
    );
    let events = root.events();
    let asked = events.iter().filter(|(kind, _)| kind == "request_info");
    assert_eq!(asked.count(), 1);
}

#[tokio::test]
async fn test_public_discovery_includes_local_request_before_child_completion() {
    let core = graph(true, &Notes::default());
    core.run("go".to_owned()).await.unwrap();
    assert_eq!(core.open_requests().len(), 2);

    let (bench, _) = bench(true);
    let mut family = Family::start(bench, "audit").await;
    family.complete("root", "seed").await;
    family.complete("root", "a").await;
    family
        .complete(&child_instance_id("root", "sub", 0).unwrap(), "b")
        .await;
    assert_eq!(family.root().end, None);
    assert_eq!(family.pending().await, ["a", "sub~0~b"]);
}

#[tokio::test]
async fn test_service_shaped_all_completed_transition_retires_child_address() {
    let (bench, notes) = bench(true);
    let mut family = Family::start(bench, "audit").await;
    let child = child_instance_id("root", "sub", 0).unwrap();
    family.complete("root", "seed").await;
    family.complete("root", "a").await;
    family.complete(&child, "b").await;
    family.reply("sub~0~b", json!(22)).await;
    family.complete(&child, "b").await;
    let root = family.root();
    assert_eq!(root.status["state"], "waiting_for_human_input");
    assert_eq!((root.requests(), family.shown()), (vec!["a"], &Value::Null));
    assert_eq!(notes.all(), ["b=22"]);
}

fn approval(id: &str) -> Value {
    let call = Content::function_call(id, "delete_file", "{}");
    serde_json::to_value(Content::approval_response(id, id == "b", Some(call))).unwrap()
}

#[tokio::test]
async fn test_cold_sdk_replay_preserves_invalid_agent_approval_and_correction() {
    let wrong = [
        json!("yes"),
        json!({"type": "function_approval_response", "id": "a"}),
        Value::Null,
    ];
    for wrong in wrong {
        for order in [["a", "b"], ["b", "a"]] {
            let client = FakeClient::new([
                answer(vec![permission("a", "a"), permission("b", "b")]),
                say("done"),
            ]);
            let mut bench = Bench::new(move || single("approvals", &node("agent", &client)));
            let waiting = bench.run("approvals", "root", json!("go")).await;
            assert_eq!(waiting.requests(), ["a", "b"]);
            bench.same_after_restart("root", &waiting).await;
            for _ in 0..2 {
                let turn = bench.answer("root", "a", wrong.clone()).await;
                assert_eq!(
                    turn.status["pending_requests"],
                    waiting.status["pending_requests"]
                );
                bench.same_after_restart("root", &turn).await;
            }
            let turn = bench.answer("root", order[0], approval(order[0])).await;
            assert_eq!((turn.requests(), turn.todo.len()), (vec![order[1]], 0));
            bench.same_after_restart("root", &turn).await;
            let turn = bench.answer("root", order[1], approval(order[1])).await;
            let contents = &turn.only().input()["contextMessages"][0]["contents"];
            let decisions: Vec<_> = contents
                .as_array()
                .unwrap()
                .iter()
                .map(|one| (one["id"].clone(), one["approved"].clone()))
                .collect();
            let expected = order.map(|id| (json!(id), json!(id == "b")));
            assert_eq!(decisions, expected);
            let end = bench.go_on("root", turn).await;
            assert!(end.end.is_some());
            bench.same_after_restart("root", &end).await;
        }
    }
}

/// An answer of a wrong type comes to the step, and the step says so. The question stays open, and the handler never runs.
#[tokio::test]
async fn test_generic_response_rejection_is_checkpointed_by_registered_activity() {
    let typed = |notes: &Notes| {
        let notes = notes.clone();
        let gate = Executor::builder("gate")
            .on(|_: String, ctx: Context<(), Vec<i64>>| {
                ctx.ask_with_id::<String, Vec<i64>>("approval", "decision".to_owned());
                async { Ok(()) }
            })
            .on_answer(
                move |_: String, answer: Vec<i64>, ctx: Context<(), Vec<i64>>| {
                    notes.add("handled");
                    ctx.output(answer);
                    async { Ok(()) }
                },
            );
        single("typed", &gate.build().unwrap())
    };
    let notes = Notes::default();
    let core = typed(&notes);
    core.run("go".to_owned()).await.unwrap();
    let wrong = core.resume().answer("approval", json!(["bad"]));
    wrong.await.unwrap_err();

    let kept = notes.clone();
    let mut bench = Bench::new(move || typed(&kept));
    let waiting = bench.run("typed", "root", json!("go")).await;
    assert_eq!(waiting.requests(), ["approval"]);
    let turn = bench.answer("root", "approval", json!(["bad"])).await;
    let step = turn.only().clone();
    let result = bench
        .activity(step.name(), step.input().clone())
        .await
        .unwrap();
    let text = result.to_string();
    assert!(!text.contains("bad"), "{text}");
    let turn = bench.go_on("root", turn).await;
    assert_eq!((turn.requests(), notes.all().len()), (vec!["approval"], 0));
    bench.same_after_restart("root", &turn).await;
    let turn = bench.answer("root", "approval", json!([7])).await;
    let end = bench.go_on("root", turn).await;
    let output: Vec<i64> = end.outputs()[0].get().unwrap();
    assert_eq!((output, notes.all().len()), (vec![7], 1));
}
