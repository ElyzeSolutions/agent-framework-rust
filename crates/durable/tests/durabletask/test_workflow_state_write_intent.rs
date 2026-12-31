//! Which writes of an executor count for the shared state of the run.

use agent_framework_workflows::{
    Context, Executor, RunnerContext, SubWorkflow, Workflow, WorkflowBuilder, WorkflowMessage,
};
use agent_framework_workflows::{DataValue, Delivery};
use serde_json::{Value, json};

use crate::bench::{Bench, Family, Notes, single, sink};

/// What an executor does with the key `conflict`.
#[derive(Clone)]
enum Step {
    Set(Value),
    Delete,
    DeleteMissing,
    Read(Value),
    Absent,
}

fn writer(steps: Vec<Step>) -> Executor {
    let run = move |_: String, ctx: Context| {
        let steps = steps.clone();
        async move {
            for step in steps {
                match step {
                    Step::Set(value) => ctx.set_state("conflict", value)?,
                    Step::Delete => ctx.delete_state("conflict")?,
                    Step::DeleteMissing => {
                        ctx.delete_state("missing").unwrap_err();
                    }
                    Step::Read(value) => assert_eq!(ctx.get_state("conflict")?, Some(value)),
                    Step::Absent => assert!(!ctx.has_state("conflict")),
                }
            }
            Ok(())
        }
    };
    Executor::function("writer", run).unwrap()
}

/// The changes that the step reports: the new values and the deleted keys.
async fn reported(executor: Executor, state: &Value) -> (Value, Value) {
    let mut bench = Bench::new(move || single("intent", &executor));
    let turn = bench.start("intent", "root", json!("go")).await;
    let mut input = turn.only().input().clone();
    input["state"] = state.clone();
    let result = bench.activity(turn.only().name(), input).await.unwrap();
    (result["changed"].clone(), result["deleted"].clone())
}

/// The state after the executor ran without a scheduler.
async fn core(executor: &Executor, state: &Value) -> Value {
    let context = RunnerContext::new();
    context.state().import(state.as_object().unwrap().clone());
    let message = WorkflowMessage::new(DataValue::new("go".to_owned()), "seed");
    executor
        .run(Delivery::new(message), &context)
        .await
        .unwrap();
    context.state().commit();
    Value::Object(context.state().export())
}

#[tokio::test]
async fn test_public_state_operations_retain_intent_and_core_buffer_semantics() {
    use Step::{Absent, Delete, DeleteMissing, Read, Set};
    let (old, new) = (json!("writer"), json!("parent"));
    let set = |value: &Value| Set(value.clone());
    let full = json!({"conflict": "writer"});
    let empty = json!({});
    let deleted = json!(["conflict"]);
    let none = Value::Null;
    let cases = [
        (&full, vec![Read(old.clone())], &none, &none, &full),
        (&full, vec![set(&old)], &full, &none, &full),
        (&full, vec![set(&new), set(&old)], &full, &none, &full),
        (
            &full,
            vec![set(&new), Delete, Absent],
            &none,
            &deleted,
            &empty,
        ),
        (
            &empty,
            vec![set(&new), Delete, Absent],
            &none,
            &deleted,
            &empty,
        ),
        (&full, vec![Delete, set(&old)], &full, &none, &full),
        (
            &empty,
            vec![set(&new), Delete, set(&old)],
            &full,
            &none,
            &full,
        ),
        (&full, vec![DeleteMissing], &none, &none, &full),
    ];
    for (before, steps, changed, deleted, after) in cases {
        let executor = writer(steps);
        assert_eq!(core(&executor, before).await, *after);
        let reported = reported(executor, before).await;
        assert_eq!((&reported.0, &reported.1), (changed, deleted));
    }
}

#[tokio::test]
async fn test_equal_assignment_is_not_suppressed_for_json_or_checkpoint_values() {
    let nested = json!({"items": [false, 0, 1.0]});
    for value in [
        Value::Null,
        json!(false),
        json!(0),
        json!(1.0),
        nested.clone(),
    ] {
        let before = json!({"conflict": value, "untouched": nested});
        let (changed, deleted) = reported(writer(vec![Step::Set(value.clone())]), &before).await;
        assert_eq!(changed.to_string(), json!({"conflict": value}).to_string());
        assert_eq!(deleted, Value::Null);
    }
}

/// Changes its copy of a list, and writes it back or not.
fn copying(writes_back: bool, restores: bool) -> Executor {
    let run = move |_: String, ctx: Context| async move {
        let mut nested: Value = ctx.get_state("nested")?.unwrap_or_default();
        nested["items"] = if restores {
            json!([false, 1])
        } else {
            json!([0, 1.0])
        };
        if writes_back {
            ctx.set_state("nested", nested)?;
        }
        Ok(())
    };
    Executor::function("mutate", run).unwrap()
}

#[tokio::test]
async fn test_in_place_mutation_and_root_copy_match_native_core() {
    let before = json!({"nested": {"items": [false, 1]}, "keep": "value"});
    for (writes_back, restores) in [(false, false), (false, true), (true, false), (true, true)] {
        let executor = copying(writes_back, restores);
        let after = core(&executor, &before).await;
        // The executor has a copy, so only a write counts.
        let is_changed = writes_back && !restores;
        assert_eq!(after["nested"] != before["nested"], is_changed);
        let (changed, deleted) = reported(executor, &before).await;
        let expected = if writes_back {
            json!({"nested": after["nested"]})
        } else {
            Value::Null
        };
        assert_eq!((changed, deleted), (expected, Value::Null));
    }
}

#[tokio::test]
async fn test_value_journal_preserves_native_core_copying_without_mutating_caller_input() {
    let run = |_: String, ctx: Context| async move {
        let mut supplied = json!({"items": [false, 1]});
        ctx.set_state("nested", &supplied)?;
        // This comes after the write, so it does not count.
        supplied["items"] = json!([0, 1.0]);
        Ok(())
    };
    let executor = Executor::function("pass-value", run).unwrap();
    let before = json!({"nested": {"items": [true]}, "keep": "value"});
    let after = core(&executor, &before).await;
    assert_eq!(
        after,
        json!({"nested": {"items": [false, 1]}, "keep": "value"})
    );
    let (changed, _) = reported(executor, &before).await;
    assert_eq!(changed, json!({"nested": {"items": [false, 1]}}));
}

/// Two executors of one wave that write the same key. A bridge notes what is there after them.
fn parallel(steps: &[Step], is_absent: bool, is_mixed: bool, notes: &Notes) -> Workflow {
    let seed = move |_: String, ctx: Context<String>| async move {
        if !is_absent {
            ctx.set_state("conflict", "writer")?;
        }
        ctx.set_state("nested", json!({"items": [false, 1]}))?;
        ctx.send("go".to_owned());
        Ok(())
    };
    let first = |_: String, ctx: Context<String>| async move {
        ctx.set_state("conflict", "parent")?;
        ctx.send("a".to_owned());
        Ok(())
    };
    let steps = steps.to_vec();
    let second = move |_: String, ctx: Context<String>| {
        let steps = steps.clone();
        async move {
            for step in steps {
                match step {
                    Step::Set(value) => ctx.set_state("conflict", value)?,
                    _ => ctx.delete_state("conflict")?,
                }
            }
            ctx.send("b".to_owned());
            Ok(())
        }
    };
    let notes = notes.clone();
    let bridge = move |source: String, ctx: Context<String>| {
        let notes = notes.clone();
        async move {
            let value: Option<String> = ctx.get_state("conflict")?;
            let nested: Option<Value> = ctx.get_state("nested")?;
            assert_eq!(nested.unwrap().to_string(), r#"{"items":[false,1]}"#);
            let text = format!("{source}:{}", value.unwrap_or_else(|| "none".to_owned()));
            notes.add(text.clone());
            ctx.send(text);
            Ok(())
        }
    };
    let seed = Executor::function("seed", seed).unwrap();
    let first = Executor::function("a", first).unwrap();
    let second = Executor::function("b", second).unwrap();
    let bridge = Executor::function("bridge", bridge).unwrap();
    let end = sink("sink");
    let sub = SubWorkflow::new("sub", &single("state-child", &sink("child")))
        .build()
        .unwrap();
    let mut targets = vec![&first, &second];
    if is_mixed {
        targets.push(&sub);
    }
    let build = WorkflowBuilder::new(&seed)
        .name("state-pipeline")
        .output_from([&end]);
    let build = build
        .fan_out(&seed, targets)
        .edge(&first, &bridge)
        .edge(&second, &bridge);
    build.edge(&bridge, &end).build().unwrap()
}

#[tokio::test]
async fn test_sdk_dispatch_order_merge_reaches_message_pipeline_independent_of_completion_order() {
    let set = |text: &str| Step::Set(json!(text));
    let modes = [
        (vec![set("writer")], false, "writer"),
        (vec![], false, "parent"),
        (vec![set("temporary"), Step::Delete], false, "none"),
        (vec![Step::Delete, set("writer")], false, "writer"),
        (vec![set("temporary"), Step::Delete], true, "none"),
    ];
    for (steps, is_absent, value) in modes {
        for case in 0..4 {
            let (is_mixed, is_reverse) = (case & 1 != 0, case & 2 != 0);
            let notes = Notes::default();
            let (kept, steps) = (notes.clone(), steps.clone());
            let bench = Bench::new(move || parallel(&steps, is_absent, is_mixed, &kept));
            let mut family = Family::start(bench, "state-pipeline").await;
            family.complete("root", "seed").await;
            let order = if is_reverse { ["b", "a"] } else { ["a", "b"] };
            family.complete("root", order[0]).await;
            assert_eq!(notes.all(), [""; 0]);
            family.complete("root", order[1]).await;
            let expected = [format!("a:{value}"), format!("b:{value}")];
            for executor in ["bridge", "bridge", "sink", "sink"] {
                family.complete("root", executor).await;
            }
            assert_eq!(notes.all(), expected);
            if is_mixed {
                assert_eq!(family.root().end, None);
                let child = agent_framework_durable::names::child_instance_id("root", "sub", 0);
                family.complete(&child.unwrap(), "child").await;
            }
            assert_eq!(family.root().texts(), expected);
        }
    }
}

#[tokio::test]
async fn test_hitl_admission_keeps_rejected_state_empty_and_journals_the_accepted_handler() {
    let notes = Notes::default();
    let kept = notes.clone();
    let mut bench = Bench::new(move || {
        let notes = kept.clone();
        let gate = Executor::builder("gate")
            .on(|_: String, ctx: Context<String>| async move {
                ctx.set_state("conflict", "writer")?;
                ctx.ask_with_id::<String, Vec<i64>>("approval", "decision".to_owned());
                Ok(())
            })
            .on_answer(move |_: String, answer: Vec<i64>, ctx: Context<String>| {
                notes.add(format!("{answer:?}"));
                async move {
                    ctx.set_state("conflict", "writer")?;
                    ctx.send("observe".to_owned());
                    Ok(())
                }
            });
        let sink = |_: String, ctx: Context<(), String>| async move {
            ctx.output(ctx.get_state("conflict")?.unwrap_or_default());
            Ok(())
        };
        let (gate, sink) = (
            gate.build().unwrap(),
            Executor::function("sink", sink).unwrap(),
        );
        let build = WorkflowBuilder::new(&gate).name("state-hitl");
        build.edge(&gate, &sink).build().unwrap()
    });
    bench.run("state-hitl", "root", json!("go")).await;
    let turn = bench.answer("root", "approval", json!(["invalid"])).await;
    let rejected = bench
        .activity(turn.only().name(), turn.only().input().clone())
        .await;
    assert_eq!(rejected.unwrap(), json!({"is_admitted": false}));
    let turn = bench.go_on("root", turn).await;
    assert_eq!(
        (turn.requests(), notes.all()),
        (vec!["approval"], Vec::new())
    );
    let turn = bench.answer("root", "approval", json!([7])).await;
    let accepted = bench
        .activity(turn.only().name(), turn.only().input().clone())
        .await;
    assert_eq!(accepted.unwrap()["changed"], json!({"conflict": "writer"}));
    let turn = bench.go_on("root", turn).await;
    assert_eq!(turn.texts(), ["writer"]);
    // One time by hand, and one time in the run.
    assert_eq!(notes.all(), ["[7]", "[7]"]);
}
