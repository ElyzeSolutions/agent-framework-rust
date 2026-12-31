//! The outputs of an inner workflow keep their types and their order.

use agent_framework_workflows::{Context, Executor, SubWorkflow, WorkflowBuilder};
use serde_json::{Value, json};

use crate::bench::{Bench, Notes, pass, single, sink};

#[tokio::test]
async fn valid_child_collection_routes_every_typed_value_in_order_after_cold_replay_async() {
    let notes = Notes::default();
    let kept = notes.clone();
    let values = [
        "null",
        "false",
        "0",
        "\"\"",
        "\" \"",
        r#"{"nested":[null,false,0,""]}"#,
    ];
    let mut bench = Bench::new(move || {
        let run = move |_: String, ctx: Context<(), Value>| {
            for value in values {
                ctx.output(serde_json::from_str::<Value>(value).unwrap());
            }
            async { Ok(()) }
        };
        let typed = |_: String, ctx: Context<(), i64>| {
            ctx.output(0);
            async { Ok(()) }
        };
        let text = |_: String, ctx: Context<(), String>| {
            ctx.output("{}".to_owned());
            async { Ok(()) }
        };
        let start = pass("start");
        let parts = [
            Executor::function("a", typed).unwrap(),
            Executor::function("b", text).unwrap(),
            Executor::function("c", run).unwrap(),
        ];
        let build = WorkflowBuilder::new(&start)
            .name("routing-child")
            .output_from(&parts);
        let child = build.fan_out(&start, &parts).build().unwrap();
        let host = SubWorkflow::new("child-host", &child).build().unwrap();
        let (number, text, value) = (kept.clone(), kept.clone(), kept.clone());
        let successor = Executor::builder("successor")
            .on(move |input: i64, _: Context| {
                number.add(format!("number {input}"));
                async { Ok(()) }
            })
            .on(move |input: String, _: Context| {
                text.add(format!("text {input}"));
                async { Ok(()) }
            })
            .on(move |input: Value, _: Context| {
                value.add(format!("json {input}"));
                async { Ok(()) }
            });
        let build = WorkflowBuilder::new(&host).name("routing-parent");
        build
            .edge(&host, &successor.build().unwrap())
            .build()
            .unwrap()
    });
    let turn = bench.run("routing-parent", "root", json!("seed")).await;
    // As in Python, a JSON value counts as what it is: `0` is a number, and `""` is a text.
    let expected = [
        "number 0",
        "text {}",
        "json null",
        "json false",
        "number 0",
        "text ",
        "text  ",
        r#"json {"nested":[null,false,0,""]}"#,
    ];
    assert_eq!(notes.all(), expected);
    bench.same_after_restart("root", &turn).await;
    assert_eq!(notes.all().len(), expected.len());
}

/// A child counts its own rounds, and its parent counts the whole child as one.
#[tokio::test]
async fn actual_child_controls_retain_halt_and_superstep_limits_async() {
    for (most, is_enough) in [(1, false), (2, true)] {
        let mut bench = Bench::new(move || {
            let child = single("routing-child", &sink("child"));
            let host = SubWorkflow::new("child-host", &child).build().unwrap();
            let end = sink("successor");
            let build = WorkflowBuilder::new(&host).name("routing-parent");
            let build = build.max_iterations(most).output_from([&end]);
            build.edge(&host, &end).build().unwrap()
        });
        let turn = bench
            .run("routing-parent", "root", json!("child result"))
            .await;
        if is_enough {
            assert_eq!(turn.texts(), ["child result"]);
        } else {
            assert!(turn.failure().contains("after 1 iterations"), "{turn:?}");
        }
    }
}
