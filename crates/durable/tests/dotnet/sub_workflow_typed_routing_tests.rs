//! The outputs of an inner workflow keep their types and their order on the way to the next executor.

use std::collections::BTreeMap;

use agent_framework_testkit::FakeClient;
use agent_framework_workflows::{
    AgentExecutorResponse, Context, Executor, SubWorkflow, Workflow, WorkflowBuilder,
};
use serde_json::{Value, json};

use crate::bench::{Bench, Notes, Todo, asker, child_completed, model, node, pass, single, sink};
use crate::boundary::{gives, texts};

/// `start`, an inner workflow with the id `child`, and an executor that notes what it gets in which handler.
fn outer(inner: &Workflow, notes: &Notes, rounds: usize) -> Workflow {
    let start = pass("start");
    let child = SubWorkflow::new("child", inner).build().unwrap();
    let last = last(notes);
    let build = WorkflowBuilder::new(&start)
        .name("typed")
        .max_iterations(rounds);
    build.chain([&start, &child, &last]).build().unwrap()
}

/// The handler for a text is not the first one.
fn last(notes: &Notes) -> Executor {
    let note = |kind: &'static str| {
        let notes = notes.clone();
        move |data: String| notes.add(format!("{kind}:{data}"))
    };
    let (map, number, text) = (note("map"), note("number"), note("text"));
    let agent = note("agent");
    let last = Executor::builder("last")
        .on(move |data: BTreeMap<String, String>, _: Context| {
            map(json!(data).to_string());
            async { Ok(()) }
        })
        .on(move |data: i64, _: Context| {
            number(data.to_string());
            async { Ok(()) }
        })
        .on(move |data: String, _: Context| {
            text(data);
            async { Ok(()) }
        })
        .on(move |data: AgentExecutorResponse, _: Context| {
            agent(data.agent_response.text());
            async { Ok(()) }
        });
    last.build().unwrap()
}

/// Starts the outer run and gives this result for the inner one.
async fn after(result: &Value, notes: &Notes) -> (Bench, crate::bench::Turn) {
    let kept = notes.clone();
    let mut bench = Bench::new(move || outer(&single("inner", &pass("leaf")), &kept, 10));
    let turn = bench.start("typed", "root", json!("go")).await;
    let turn = bench.step("root", turn.only()).await;
    let Todo::Child { id, .. } = turn.only() else {
        panic!("an inner run: {turn:?}");
    };
    let turn = bench.feed("root", vec![child_completed(*id, result)]).await;
    let turn = bench.go_on("root", turn).await;
    bench.same_after_restart("root", &turn).await;
    (bench, turn)
}

#[tokio::test]
async fn invalid_child_collection_rejects_all_messages_and_controls_after_cold_replay_async() {
    let good = json!({"type": "string", "value": "must not be routed"});
    let wrong = [
        json!(null),
        json!(42),
        json!("text"),
        json!({}),
        json!({"value": "text"}),
        json!({"type": 42, "value": "text"}),
        json!({"type": null, "value": "text"}),
    ];
    for one in wrong {
        for place in 0..3 {
            for halts in [false, true] {
                let mut outputs = vec![good.clone(), good.clone()];
                outputs.insert(place, one.clone());
                let result = json!({
                    "__subworkflow_result__": true,
                    "outputs": outputs,
                    "progress": [good],
                    "halted": halts,
                });
                let notes = Notes::default();
                let (_, turn) = after(&result, &notes).await;
                let text = turn.failure();
                assert!(text.contains("wrong form"), "{one}: {text}");
                assert_eq!(notes.all(), [""; 0]);
                assert!(!turn.status.to_string().contains("must not"));
            }
        }
    }
}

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

#[tokio::test]
async fn child_runner_routes_opaque_string_to_non_first_handler_after_cold_replay_async() {
    for text in texts() {
        for kind in ["activity", "agent", "request"] {
            let (notes, client) = (Notes::default(), model(&[&text]));
            let (kept, given) = (notes.clone(), text.clone());
            let mut bench = Bench::new(move || outer(&inner(kind, &given, &client), &kept, 10));
            let mut turn = bench.start("typed", "root", json!("go")).await;
            turn = bench.step("root", turn.only()).await;
            let Todo::Child {
                id,
                name,
                instance,
                input,
            } = turn.only().clone()
            else {
                panic!("an inner run: {turn:?}");
            };
            let inner = bench.start_as(&name, &instance, Some("root"), &input).await;
            let mut inner = bench.go_on(&instance, inner).await;
            if kind == "request" {
                assert_eq!(inner.requests(), ["approval"]);
                inner = bench.answer(&instance, "approval", json!(text)).await;
                inner = bench.go_on(&instance, inner).await;
            }
            bench.same_after_restart(&instance, &inner).await;
            let done = crate::bench::child_ended(id, &inner);
            let turn = bench.feed("root", vec![done]).await;
            let turn = bench.go_on("root", turn).await;
            bench.same_after_restart("root", &turn).await;
            let expected = match kind {
                "agent" => format!("agent:{text}"),
                "request" => format!("text:go={text}"),
                _ => format!("text:{text}"),
            };
            assert_eq!(notes.all(), [expected], "{kind}");
        }
    }
}

fn inner(kind: &str, text: &str, client: &FakeClient) -> Workflow {
    let leaf = match kind {
        "agent" => {
            // The answer of the agent goes on as a message, and the next executor gives it as the output.
            let agent = node("writer", client);
            let run = |data: AgentExecutorResponse, ctx: Context<(), AgentExecutorResponse>| {
                ctx.output(data);
                async { Ok(()) }
            };
            let last = Executor::function("given", run).unwrap();
            let build = WorkflowBuilder::new(&agent).name("inner");
            let build = build.output_from([&last]).edge(&agent, &last);
            return build.build().unwrap();
        }
        "request" => asker("leaf", "approval"),
        _ => gives("leaf", text),
    };
    single("inner", &leaf)
}

#[tokio::test]
async fn actual_child_controls_retain_halt_and_superstep_limits_async() {
    // The first step and the inner run are two rounds, and the last step is the third one.
    for (halts, rounds) in [(false, 2), (true, 2), (false, 3)] {
        let notes = Notes::default();
        let kept = notes.clone();
        let mut bench = Bench::new(move || {
            let run = move |_: String, ctx: Context<(), String>| {
                ctx.output("child result".to_owned());
                if halts {
                    ctx.halt();
                }
                async { Ok(()) }
            };
            let inner = single("inner", &Executor::function("leaf", run).unwrap());
            outer(&inner, &kept, rounds)
        });
        let turn = bench.run("typed", "root", json!("go")).await;
        bench.same_after_restart("root", &turn).await;
        if halts {
            assert_eq!(turn.texts(), [""; 0]);
            let halted = ("halted".to_owned(), "child".to_owned());
            assert!(turn.events().contains(&halted));
            assert_eq!(notes.all(), [""; 0]);
        } else if rounds == 2 {
            let text = "Workflow did not converge after 2 iterations.";
            assert!(turn.failure().contains(text), "{}", turn.failure());
            assert_eq!(notes.all(), [""; 0]);
        } else {
            assert_eq!(turn.texts(), [""; 0]);
            assert_eq!(notes.all(), ["text:child result"]);
        }
    }
}
