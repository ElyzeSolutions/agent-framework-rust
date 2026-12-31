//! Joins, names that look like control names, and the exact JSON of the shared state.

use agent_framework_core::types::Content;
use agent_framework_testkit::{FakeClient, answer, say};
use agent_framework_workflows::{
    Condition, Context, DataType, Executor, SubWorkflow, Workflow, WorkflowBuilder, WorkflowData,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::bench::{Bench, Family, Notes, both, model, node, permission, relay, single, wire_ids};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Typed {
    value: Value,
}

impl WorkflowData for Typed {
    fn data_type() -> DataType {
        DataType::named("typed")
    }
}

/// Which texts come to the join, and how.
#[derive(Clone, Copy)]
struct Fan {
    is_targeted: bool,
    left: &'static [&'static str],
    right: &'static [&'static str],
    has_later_left: bool,
}

/// `left` and `right` join in `sink`. The right one can start the left one again.
fn fan_in<T: WorkflowData>(
    fan: Fan,
    notes: &Notes,
    wrap: fn(&str) -> T,
    read: fn(&T) -> String,
) -> Workflow {
    let seed = Executor::function("seed", |_: String, ctx: Context<String>| {
        ctx.send_to("left", "first".to_owned());
        ctx.send_to("delay", "right-trigger".to_owned());
        async { Ok(()) }
    });
    let give = move |ctx: &Context<(String, T)>, texts: &[&str]| {
        for text in texts {
            if fan.is_targeted {
                ctx.send_to("sink", wrap(text));
            } else {
                ctx.send(wrap(text));
            }
        }
    };
    let left = Executor::function("left", move |message: String, ctx: Context<(String, T)>| {
        give(
            &ctx,
            if message == "first" {
                fan.left
            } else {
                &["L2"]
            },
        );
        async { Ok(()) }
    });
    let right = Executor::function("right", move |_: String, ctx: Context<(String, T)>| {
        give(&ctx, fan.right);
        if fan.has_later_left {
            ctx.send_to("left", "second".to_owned());
        }
        async { Ok(()) }
    });
    let notes = notes.clone();
    let sink = Executor::function("sink", move |all: Vec<T>, ctx: Context| {
        assert_eq!(ctx.source_ids(), ["left", "right"]);
        ctx.source_id().unwrap_err();
        let texts: Vec<String> = all.iter().map(read).collect();
        notes.add(texts.join("+"));
        async { Ok(()) }
    });
    let (seed, delay) = (seed.unwrap(), relay("delay"));
    let (left, right, sink) = (left.unwrap(), right.unwrap(), sink.unwrap());
    let is_second = Condition::new("is_second", |text: &String| text == "second");
    let build = WorkflowBuilder::new(&seed).name("second-fanin");
    let build = build.fan_out(&seed, [&left, &delay]).edge(&delay, &right);
    let build = build.fan_in([&left, &right], &sink);
    build.edge_when(&right, &left, is_second).build().unwrap()
}

#[tokio::test]
async fn test_fanin_flushes_each_arrival_not_each_result_or_superstep() {
    type Case = (
        &'static [&'static str],
        &'static [&'static str],
        bool,
        &'static [&'static str],
    );
    let cases: [Case; 5] = [
        (&["L1"], &["R1"], false, &["L1+R1"]),
        (&["L1"], &[], false, &[]),
        (&["L1", "L1b"], &["R1"], false, &["L1+L1b+R1"]),
        (&["L1"], &["R1", "R2"], true, &["L1+R1", "L2+R2"]),
        (&["L1"], &["R1", "R2"], false, &["L1+R1"]),
    ];
    for (left, right, has_later_left, expected) in cases {
        for is_targeted in [false, true] {
            let fan = Fan {
                is_targeted,
                left,
                right,
                has_later_left,
            };
            let typed = |text: &str| Typed { value: json!(text) };
            let read = |typed: &Typed| typed.value.as_str().unwrap().to_owned();
            let (notes, ..) = both(move |notes| fan_in(fan, notes, typed, read)).await;
            assert_eq!(notes, expected);
        }
    }
}

const NAMES: [&str; 5] = [
    "business",
    "business__hitl_response__",
    "__hitl_response__business",
    "__hitl_response__",
    "__hitl_response___approval",
];

/// Sends this value on.
fn sending(id: &'static str, value: Value) -> Executor {
    let run = move |_: String, ctx: Context<(String, Value)>| {
        match &value {
            Value::String(text) => ctx.send(text.clone()),
            other => ctx.send(other.clone()),
        }
        async { Ok(()) }
    };
    Executor::function(id, run).unwrap()
}

/// Notes what it gets and from whom.
fn business(notes: &Notes) -> Executor {
    let notes = notes.clone();
    let run = move |message: Value, ctx: Context| {
        assert_eq!(ctx.request_id(), None);
        notes.add(format!("{message}<{}", ctx.source_ids().join(",")));
        async { Ok(()) }
    };
    Executor::function("sink", run).unwrap()
}

#[tokio::test]
async fn test_business_source_names_and_payload_fields_never_authorize_hitl() {
    let like_an_answer = json!({
        "request_id": "approval",
        "original_request": "decision",
        "response": true,
        "is_hitl_response": true,
        "kind": "response",
    });
    for id in NAMES {
        for value in [json!("ordinary-business"), like_an_answer.clone()] {
            let expected = format!("{value}<{id}");
            let (notes, bench, _) = both(move |notes| {
                let (source, sink) = (sending(id, value.clone()), business(notes));
                let build = WorkflowBuilder::new(&source).name("second-prefix");
                build.edge(&source, &sink).build().unwrap()
            })
            .await;
            assert_eq!(notes, [expected]);
            assert_eq!(bench.steps.len(), 2);
        }
    }
}

#[tokio::test]
async fn test_business_control_names_reach_agent_dispatch() {
    for id in NAMES {
        let client = model(&["done"]);
        let mut bench = Bench::new(move || {
            let source = sending(id, json!("ordinary-business"));
            let build = WorkflowBuilder::new(&source).name("second-agent-prefix");
            build.edge(&source, &node("sink", &client)).build().unwrap()
        });
        let turn = bench.run("second-agent-prefix", "root", json!("go")).await;
        assert!(turn.end.is_some());
        let [(_, request)] = &*bench.asked else {
            panic!("one request: {:?}", bench.asked);
        };
        assert_eq!(request["message"], "ordinary-business");
        assert_eq!(wire_ids(request).len(), 1);
    }
}

/// Asks with a typed question.
fn typed_gate() -> Workflow {
    let gate = Executor::builder("gate")
        .on(|_: String, ctx: Context<(), Value>| {
            let question = Typed {
                value: json!("decision"),
            };
            ctx.ask_with_id::<Typed, Value>("approval", question);
            async { Ok(()) }
        })
        .on_answer(|question: Typed, answer: Value, ctx: Context<(), Value>| {
            assert_eq!(question.value, "decision");
            assert_eq!(ctx.request_id(), Some("approval"));
            ctx.output(json!({"approved": answer["approved"]}));
            async { Ok(()) }
        });
    single("second-gate", &gate.build().unwrap())
}

#[tokio::test]
async fn test_genuine_typed_hitl_keeps_registered_root_and_child_routing() {
    let decision = json!({"approved": true});
    let mut family = Family::start(Bench::new(typed_gate), "second-gate").await;
    family.complete("root", "gate").await;
    assert_eq!(family.pending().await, ["approval"]);
    assert!(family.reply("approval", decision.clone()).await);
    family.complete("root", "gate").await;
    assert_eq!(family.root().outputs()[0].to_json().unwrap(), decision);

    // The same as an inner workflow whose step has a name like a control name.
    let id = "__hitl_response___approval";
    let notes = Notes::default();
    let kept = notes.clone();
    let bench = Bench::new(move || {
        let child = SubWorkflow::new(id, &typed_gate()).propagate_requests();
        let (child, sink) = (child.build().unwrap(), business(&kept));
        let build = WorkflowBuilder::new(&child).name("second-parent");
        build.edge(&child, &sink).build().unwrap()
    });
    let mut family = Family::start(bench, "second-parent").await;
    let child = agent_framework_durable::names::child_instance_id("root", id, 0).unwrap();
    family.complete(&child, "gate").await;
    let path = format!("{id}~0~approval");
    assert_eq!(family.pending().await, [path.as_str()]);
    assert!(family.reply(&path, decision.clone()).await);
    family.complete(&child, "gate").await;
    family.complete("root", "sink").await;
    assert!(family.root().end.is_some());
    assert_eq!(notes.all(), [format!("{decision}<{id}")]);
}

#[tokio::test]
async fn test_genuine_agent_hitl_metadata_survives_multiple_reply_queue() {
    let client = FakeClient::new([
        answer(vec![
            permission("first", "first"),
            permission("second", "second"),
        ]),
        say("done"),
    ]);
    let mut bench = Bench::new(move || single("second-agent-hitl", &node("agent", &client)));
    bench.run("second-agent-hitl", "root", json!("go")).await;
    for id in ["first", "second"] {
        assert_eq!(bench.asked.len(), 1);
        let call = Content::function_call(id, "delete_file", "{}");
        let decision = Content::approval_response(id, true, Some(call));
        let decision = serde_json::to_value(decision).unwrap();
        let turn = bench.answer("root", id, decision).await;
        let turn = bench.go_on("root", turn).await;
        assert_eq!(turn.end.is_some(), id == "second");
    }
    let [_, (_, request)] = &*bench.asked else {
        panic!("two requests: {:?}", bench.asked);
    };
    let contents = request["contextMessages"][0]["contents"]
        .as_array()
        .unwrap();
    let contents: Vec<_> = contents
        .iter()
        .map(|one| (&one["id"], &one["type"], &one["approved"]))
        .collect();
    let of = json!(["first", "second", "function_approval_response", true]);
    assert_eq!(
        contents,
        [(&of[0], &of[2], &of[3]), (&of[1], &of[2], &of[3])]
    );
}

#[tokio::test]
async fn test_registered_activity_does_not_infer_control_from_names_or_truthiness() {
    let notes = Notes::default();
    let kept = notes.clone();
    let mut bench = Bench::new(move || {
        let source = sending("source", json!("ordinary-business"));
        let build = WorkflowBuilder::new(&source).name("second-direct");
        build.edge(&source, &business(&kept)).build().unwrap()
    });
    let turn = bench.start("second-direct", "root", json!("go")).await;
    let turn = bench.step("root", turn.only()).await;
    for flag in [Value::Null, json!(false), json!(0), json!(1), json!("true")] {
        let mut input = turn.only().input().clone();
        input["delivery"]["sources"] = json!(["__hitl_response__", "__hitl_response___approval"]);
        input["is_hitl_response"] = flag.clone();
        input["delivery"]["is_hitl_response"] = flag;
        bench.activity(turn.only().name(), input).await.unwrap();
    }
    let expected = r#""ordinary-business"<__hitl_response__,__hitl_response___approval"#;
    assert_eq!(notes.all(), [expected; 5]);
}

/// Sets `value` one time and then again, and looks at it.
fn state_steps(before: &Value, after: &Value, notes: &Notes) -> Workflow {
    let (before, after, notes) = (before.clone(), after.clone(), notes.clone());
    let seed = move |_: String, ctx: Context<String>| {
        let before = before.clone();
        async move {
            ctx.set_state("value", before)?;
            ctx.set_state(
                "custom",
                Typed {
                    value: json!({"unchanged": [false, 0, 1.0]}),
                },
            )?;
            ctx.send("write".to_owned());
            Ok(())
        }
    };
    let writer = move |_: String, ctx: Context<String>| {
        let after = after.clone();
        async move {
            ctx.set_state("value", after)?;
            ctx.send("observe".to_owned());
            Ok(())
        }
    };
    let observe = move |_: String, ctx: Context| {
        let notes = notes.clone();
        async move {
            let value: Value = ctx.get_state("value")?.unwrap_or_default();
            let custom: Option<Typed> = ctx.get_state("custom")?;
            let unchanged = json!({"unchanged": [false, 0, 1.0]});
            assert_eq!(custom, Some(Typed { value: unchanged }));
            notes.add(value.to_string());
            Ok(())
        }
    };
    let seed = Executor::function("seed", seed).unwrap();
    let writer = Executor::function("writer", writer).unwrap();
    let observe = Executor::function("observe", observe).unwrap();
    let build = WorkflowBuilder::new(&seed).name("second-state");
    build.chain([&seed, &writer, &observe]).build().unwrap()
}

#[tokio::test]
async fn test_registered_state_diff_preserves_wire_types_across_later_dispatch() {
    for (before, after) in [
        (json!(false), json!(0)),
        (json!(0), json!(false)),
        (json!(true), json!(1)),
        (json!(1), json!(true)),
        (json!(1), json!(1.0)),
        (json!(1.0), json!(1)),
        (json!({"items": [false]}), json!({"items": [0]})),
        (json!({"items": [1]}), json!({"items": [1.0]})),
        (json!(false), json!(false)),
        (Value::Null, Value::Null),
        (json!({"a": false, "b": 1.0}), json!({"b": 1.0, "a": false})),
    ] {
        let kept = after.clone();
        let make = move |notes: &Notes| state_steps(&before, &kept, notes);
        let (notes, ..) = both(make).await;
        // As text, because 1 and 1.0 must stay different.
        assert_eq!(notes, [after.to_string()]);
    }
}
