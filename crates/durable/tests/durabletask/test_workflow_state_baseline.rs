//! An executor that only reads the shared state changes nothing.

use std::collections::HashSet;

use agent_framework_durable::names::child_instance_id;
use agent_framework_workflows::{Context, Executor, SubWorkflow, Workflow, WorkflowBuilder};
use serde_json::{Value, json};

use crate::bench::{Bench, Family, single, sink};

/// A writer and a reader in one wave. A set has another order of its members in each process.
fn shared(is_mixed: bool) -> Workflow {
    let seed = |_: String, ctx: Context<String>| async move {
        let members: HashSet<String> = (0..20).map(|number| format!("member-{number}")).collect();
        ctx.set_state("x", members)?;
        ctx.set_state("keep", json!([false, 0]))?;
        ctx.send("go".to_owned());
        Ok(())
    };
    let writer = |_: String, ctx: Context<String>| async move {
        ctx.set_state("x", "sibling-write")?;
        ctx.send("written".to_owned());
        Ok(())
    };
    let reader = |_: String, ctx: Context| async move {
        let members: HashSet<String> = ctx.get_state("x")?.unwrap_or_default();
        assert_eq!(members.len(), 20);
        Ok(())
    };
    let end = |_: String, ctx: Context<(), Value>| async move {
        let (x, keep): (Option<Value>, Option<Value>) =
            (ctx.get_state("x")?, ctx.get_state("keep")?);
        ctx.output(json!({"x": x, "keep": keep}));
        Ok(())
    };
    let step = Executor::function("seed", seed).unwrap();
    let writer = Executor::function("writer", writer).unwrap();
    let reader = Executor::function("reader", reader).unwrap();
    let end = Executor::function("sink", end).unwrap();
    let sub = SubWorkflow::new("sub", &single("inner", &sink("child")))
        .build()
        .unwrap();
    let mut targets = vec![&writer, &reader];
    if is_mixed {
        targets.push(&sub);
    }
    let build = WorkflowBuilder::new(&step)
        .name("state-process")
        .output_from([&end]);
    build
        .fan_out(&step, targets)
        .edge(&writer, &end)
        .build()
        .unwrap()
}

#[tokio::test]
async fn test_read_only_set_in_another_process_does_not_overwrite_sibling() {
    for (is_mixed, order) in [
        (false, ["writer", "reader"]),
        (false, ["reader", "writer"]),
        (true, ["writer", "reader"]),
        (true, ["reader", "writer"]),
    ] {
        let mut family = Family::start(Bench::new(move || shared(is_mixed)), "state-process").await;
        for executor in ["seed", order[0], order[1], "sink"] {
            family.complete("root", executor).await;
        }
        if is_mixed {
            assert_eq!(family.root().end, None);
            family
                .complete(&child_instance_id("root", "sub", 0).unwrap(), "child")
                .await;
        }
        let output = family.root().outputs()[0].to_json().unwrap();
        assert_eq!(output, json!({"x": "sibling-write", "keep": [false, 0]}));
    }
}

#[tokio::test]
async fn test_nested_type_changes_and_explicit_intent_follow_core_without_native_equality() {
    for (before, after) in [
        (json!(false), json!(0)),
        (json!(0), json!(false)),
        (json!(1), json!(1.0)),
        (json!(1.0), json!(1)),
        (json!(false), json!(false)),
    ] {
        for writes_back in [false, true] {
            let new = after.clone();
            let mut bench = Bench::new(move || {
                let new = new.clone();
                let run = move |_: String, ctx: Context| {
                    let new = new.clone();
                    async move {
                        let mut nested: Value = ctx.get_state("nested")?.unwrap_or_default();
                        nested["items"][0] = new;
                        if writes_back {
                            ctx.set_state("nested", nested)?;
                        }
                        Ok(())
                    }
                };
                single("nested", &Executor::function("mutate", run).unwrap())
            });
            let turn = bench.start("nested", "root", json!("go")).await;
            let mut input = turn.only().input().clone();
            input["state"] = json!({"nested": {"items": [before]}, "keep": [false, 0]});
            let result = bench.activity(turn.only().name(), input).await.unwrap();
            let expected = if writes_back {
                json!({"nested": {"items": [after]}})
            } else {
                Value::Null
            };
            assert_eq!(result["changed"].to_string(), expected.to_string());
        }
    }
}
