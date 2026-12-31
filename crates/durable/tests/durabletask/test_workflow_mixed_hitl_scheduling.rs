//! Questions of a workflow and of the workflows inside of it, open at the same time.

use agent_framework_durable::durabletask::wire::ExecutionTerminatedEvent;
use agent_framework_durable::durabletask::wire::history_event::EventType;
use agent_framework_durable::names::child_instance_id;
use agent_framework_workflows::{Context, Executor, SubWorkflow, Workflow, WorkflowBuilder};
use serde_json::{Value, json};

use crate::bench::{Bench, End, Family, Notes, Todo, Turn, child_ended, failed, single};

/// Which of the two targets of the seed comes first.
#[derive(Clone, Copy, Default, PartialEq)]
enum First {
    #[default]
    Agent,
    Child,
}

impl First {
    fn child_if(is_child: bool) -> Self {
        if is_child { Self::Child } else { Self::Agent }
    }
}

/// How a test wants its workflow.
#[derive(Clone, Copy, Default)]
struct Shape {
    is_nested: bool,
    first: First,
    has_two: bool,
    has_sibling: bool,
    most: Option<usize>,
}

fn seed(has_two: bool) -> Executor {
    let run = move |text: String, ctx: Context<String>| {
        ctx.send(text.clone());
        if has_two {
            ctx.send_to("sub", text);
        }
        async { Ok(()) }
    };
    Executor::function("seed", run).unwrap()
}

/// Asks as `b` and gives the answer as an output.
fn inner(shape: Shape, name: &str, key: &'static str, notes: &Notes) -> Workflow {
    let notes = notes.clone();
    let child = Executor::builder("child")
        .on(|_: String, ctx: Context<(), Value>| {
            ctx.ask_with_id::<String, i64>("b", "child".to_owned());
            async { Ok(()) }
        })
        .on_answer(move |_: String, answer: i64, ctx: Context<(), Value>| {
            notes.add(format!("{key}={answer}"));
            ctx.output(json!({ key: answer }));
            async { Ok(()) }
        });
    let leaf = single(&format!("{name}-leaf"), &child.build().unwrap());
    if !shape.is_nested {
        return leaf;
    }
    let leaf = SubWorkflow::new("leaf", &leaf)
        .propagate_requests()
        .direct_output();
    single(&format!("{name}-middle"), &leaf.build().unwrap())
}

/// The parent asks `a`, and then `c`. The child asks `b`.
fn mixed(shape: Shape, notes: &Notes) -> Workflow {
    let note = notes.clone();
    let parent = Executor::builder("parent")
        .on(move |_: String, ctx: Context<Value, Value>| async move {
            ctx.set_state("conflict", "parent")?;
            ctx.ask_with_id::<String, i64>("a", "parent".to_owned());
            if shape.has_sibling {
                ctx.ask_with_id::<String, i64>("d", "sibling".to_owned());
            }
            Ok(())
        })
        .on_answer(move |_: String, answer: i64, ctx: Context<Value, Value>| {
            let note = note.clone();
            async move {
                let id = ctx.request_id().unwrap_or_default().to_owned();
                let conflict: Option<String> = ctx.get_state("conflict")?;
                note.add(format!("{id}={answer}<{}", conflict.unwrap_or_default()));
                if id == "a" {
                    ctx.set_state("conflict", "reply")?;
                    ctx.ask_with_id::<String, i64>("c", "follow-up".to_owned());
                }
                ctx.output(json!({ &id: answer }));
                ctx.send(json!({ &id: answer }));
                Ok(())
            }
        })
        .build()
        .unwrap();
    let writer = |_: String, ctx: Context<Value, Value>| async move {
        ctx.set_state("conflict", "writer")?;
        ctx.output(json!({"writer": 1}));
        ctx.send(json!({"writer": 1}));
        Ok(())
    };
    let writer = Executor::function("writer", writer).unwrap();
    let sink = |message: Value, ctx: Context<(), Value>| async move {
        ctx.output(json!({ "sink": message }));
        Ok(())
    };
    let sink = Executor::function("sink", sink).unwrap();
    let seed = seed(shape.has_two);
    let sub = SubWorkflow::new("sub", &inner(shape, "mixed", "b", notes));
    let sub = sub.propagate_requests().direct_output().build().unwrap();
    let targets = if shape.first == First::Child {
        [&sub, &parent, &writer]
    } else {
        [&parent, &writer, &sub]
    };
    let mut build = WorkflowBuilder::new(&seed)
        .name("mixed-root")
        .output_from([&parent, &writer, &sub, &sink])
        .fan_out(&seed, targets)
        .edge(&parent, &sink)
        .edge(&writer, &sink);
    if let Some(most) = shape.most {
        build = build.max_iterations(most);
    }
    build.build().unwrap()
}

/// The answer of the parent goes over two more executors, and the output of the child to a collector.
fn downstream(shape: Shape, notes: &Notes) -> Workflow {
    let note = notes.clone();
    let parent = Executor::builder("parent")
        .on(|_: String, ctx: Context<i64>| async move {
            ctx.set_state("conflict", "parent")?;
            ctx.ask_with_id::<String, i64>("a", "parent".to_owned());
            Ok(())
        })
        .on_answer(move |_: String, answer: i64, ctx: Context<i64>| {
            note.add(format!("parent={answer}"));
            async move {
                assert_eq!(ctx.get_state("conflict")?, Some("writer".to_owned()));
                ctx.set_state("conflict", "reply")?;
                ctx.send(answer);
                Ok(())
            }
        })
        .build()
        .unwrap();
    let writer = |_: String, ctx: Context| async move {
        ctx.set_state("conflict", "writer")?;
        Ok(())
    };
    let writer = Executor::function("writer", writer).unwrap();
    let note = notes.clone();
    let bridge = move |message: i64, ctx: Context<i64>| {
        note.add(format!("bridge={message}"));
        async move {
            assert_eq!(ctx.get_state("conflict")?, Some("reply".to_owned()));
            ctx.set_state("conflict", "bridge")?;
            ctx.send(message + 1);
            Ok(())
        }
    };
    let bridge = Executor::function("bridge", bridge).unwrap();
    let note = notes.clone();
    let signaler = move |message: i64, ctx: Context<(), Value>| {
        note.add(format!("signaler={message}"));
        async move {
            assert_eq!(ctx.get_state("conflict")?, Some("bridge".to_owned()));
            ctx.output(json!({ "signal": message }));
            Ok(())
        }
    };
    let signaler = Executor::function("signaler", signaler).unwrap();
    let collector = |message: Value, ctx: Context<(), Value>| async move {
        assert_eq!(ctx.get_state("conflict")?, Some("bridge".to_owned()));
        ctx.output(message);
        Ok(())
    };
    let collector = Executor::function("collector", collector).unwrap();
    let seed = seed(shape.has_two);
    let sub = SubWorkflow::new("sub", &inner(shape, "causal", "child", notes));
    let sub = sub.propagate_requests().build().unwrap();
    let targets = if shape.first == First::Child {
        [&sub, &parent, &writer]
    } else {
        [&parent, &writer, &sub]
    };
    WorkflowBuilder::new(&seed)
        .name("causal-root")
        .output_from([&signaler, &collector])
        .fan_out(&seed, targets)
        .chain([&parent, &bridge, &signaler])
        .edge(&sub, &collector)
        .build()
        .unwrap()
}

async fn start(make: fn(Shape, &Notes) -> Workflow, shape: Shape, name: &str) -> (Family, Notes) {
    let notes = Notes::default();
    let kept = notes.clone();
    let bench = Bench::new(move || make(shape, &kept));
    (Family::start(bench, name).await, notes)
}

fn child(number: u64) -> String {
    child_instance_id("root", "sub", number).unwrap()
}

/// The instance that asks in this child, and the path to its question.
fn owner(shape: Shape, number: u64) -> (String, String) {
    if shape.is_nested {
        let leaf = child_instance_id(&child(number), "leaf", 0).unwrap();
        (leaf, format!("sub~{number}~leaf~0~b"))
    } else {
        (child(number), format!("sub~{number}~b"))
    }
}

fn outputs(turn: &Turn) -> Value {
    let Some(End::Completed(outputs)) = &turn.end else {
        panic!("the run must complete: {turn:?}");
    };
    let outputs = outputs.as_array().unwrap().iter();
    outputs.map(|output| output["value"].clone()).collect()
}

fn terminated() -> EventType {
    EventType::ExecutionTerminated(ExecutionTerminatedEvent {
        input: Some("\"cancelled\"".to_owned()),
        ..ExecutionTerminatedEvent::default()
    })
}

/// The end of a child with an error.
fn child_failed(family: &Family, child: &str) -> EventType {
    let turn = Turn {
        todo: Vec::new(),
        status: Value::Null,
        end: Some(End::Failed("child failed".to_owned())),
    };
    child_ended(family.action_of(child), &turn)
}

#[tokio::test]
async fn test_real_downstream_signaler_advances_two_waves_before_child_join_and_cold_replays() {
    for case in 0..16 {
        let shape = Shape {
            is_nested: case & 1 != 0,
            first: First::child_if(case & 2 != 0),
            has_two: true,
            ..Shape::default()
        };
        let (is_early, is_reverse) = (case & 4 != 0, case & 8 != 0);
        let (mut family, notes) = start(downstream, shape, "causal-root").await;
        if is_early {
            // The answer is there before the question.
            family
                .feed("root", crate::bench::raised("a", &json!(10)))
                .await;
        }
        family.complete("root", "seed").await;
        let owners = [owner(shape, 0), owner(shape, 1)];
        for (instance, _) in &owners {
            family.complete(instance, "child").await;
        }
        for executor in if is_early {
            ["parent", "writer"]
        } else {
            ["writer", "parent"]
        } {
            assert_eq!(notes.all(), [""; 0]);
            family.complete("root", executor).await;
        }
        if !is_early {
            assert!(family.reply("a", json!(10)).await);
        }
        family.complete("root", "parent").await;
        assert_eq!(family.open("root"), ["dafx-causal-root-bridge"]);
        family.complete("root", "bridge").await;
        family.complete("root", "signaler").await;
        assert_eq!(notes.all(), ["parent=10", "bridge=10", "signaler=11"]);
        assert_eq!(
            (family.root().end.as_ref(), family.open("root")),
            (None, vec![])
        );
        assert_eq!(family.pending().await, [owners[0].1.as_str(), &owners[1].1]);

        for (path, answer) in [(&owners[0].1, 11), (&owners[1].1, 12)] {
            assert!(family.reply(path, json!(answer)).await);
        }
        let (first, second) = if is_reverse { (1, 0) } else { (0, 1) };
        family.complete(&owners[first].0, "child").await;
        let rest = json!({"sub": {second.to_string(): child(u64::from(!is_reverse))}});
        assert_eq!(*family.shown(), rest);
        family.complete("root", "collector").await;
        family.complete(&owners[second].0, "child").await;
        family.complete("root", "collector").await;
        let expected = json!([{"signal": 11}, {"child": 11 + first}, {"child": 11 + second}]);
        assert_eq!(outputs(family.root()), expected);
        assert_eq!(*family.shown(), Value::Null);
        assert_eq!(family.bench.steps.len(), 12);
    }
}

#[tokio::test]
async fn test_ready_later_child_routes_to_collector_that_answers_earlier_child() {
    let shape = Shape {
        first: First::Child,
        has_two: true,
        ..Shape::default()
    };
    let (mut family, _) = start(downstream, shape, "causal-root").await;
    family.complete("root", "seed").await;
    for number in [0, 1] {
        family.complete(&child(number), "child").await;
    }
    family.complete("root", "parent").await;
    family.complete("root", "writer").await;
    family.reply("a", json!(10)).await;
    for executor in ["parent", "bridge", "signaler"] {
        family.complete("root", executor).await;
    }
    family.reply("sub~1~b", json!(12)).await;
    family.complete(&child(1), "child").await;
    assert_eq!(family.pending().await, ["sub~0~b"]);
    assert_eq!(*family.shown(), json!({"sub": {"0": child(0)}}));
    // The collector works while the first child still waits.
    let collector = family.pick("root", "collector");
    let result = family.bench.perform("root", &collector).await;
    family.reply("sub~0~b", json!(11)).await;
    family.feed("root", result).await;
    family.complete(&child(0), "child").await;
    family.complete("root", "collector").await;
    let expected = json!([{"signal": 11}, {"child": 12}, {"child": 11}]);
    assert_eq!(outputs(family.root()), expected);
}

#[tokio::test]
async fn test_waiting_for_child_at_wave_budget_does_not_spend_another_iteration() {
    let shape = Shape {
        most: Some(7),
        ..Shape::default()
    };
    let (mut family, _) = start(mixed, shape, "mixed-root").await;
    for executor in ["seed", "parent", "writer", "sink"] {
        family.complete("root", executor).await;
    }
    family.complete(&child(0), "child").await;
    for _ in 0..3 {
        // A wrong answer costs no round.
        family.reply("a", json!("invalid")).await;
        family.complete("root", "parent").await;
    }
    for (request, answer) in [("a", 10), ("c", 12)] {
        family.reply(request, json!(answer)).await;
        family.complete("root", "parent").await;
        family.complete("root", "sink").await;
    }
    family.reply("sub~0~b", json!(11)).await;
    family.complete(&child(0), "child").await;
    assert!(matches!(family.root().end, Some(End::Completed(_))));
}

#[tokio::test]
async fn test_rejected_event_is_consumed_once_before_corrected_reply_on_cold_sdks() {
    let wrong = [
        json!("invalid"),
        json!({"__pickled__": "none", "__type__": "builtins:str"}),
    ];
    for (is_early, wrong) in [false, true]
        .into_iter()
        .flat_map(|is| wrong.iter().map(move |w| (is, w)))
    {
        let shape = Shape {
            has_sibling: true,
            ..Shape::default()
        };
        let (mut family, notes) = start(mixed, shape, "mixed-root").await;
        let event = crate::bench::raised("a", wrong);
        if is_early {
            family.feed("root", event.clone()).await;
        }
        family.complete("root", "seed").await;
        family.complete(&child(0), "child").await;
        for executor in ["parent", "writer", "sink"] {
            family.complete("root", executor).await;
        }
        if !is_early {
            family.feed("root", event).await;
        }
        let asked = family.root().status["pending_requests"].clone();
        assert_eq!((family.open("root").len(), notes.all().len()), (1, 0));
        let all = ["a", "d", "sub~0~b"];
        assert_eq!(family.pending().await, all);
        family.complete("root", "parent").await;
        assert_eq!((family.open("root").len(), notes.all().len()), (0, 0));
        assert_eq!(family.pending().await, all);
        assert_eq!(family.root().status["pending_requests"], asked);

        family.reply("a", json!(10)).await;
        family.complete("root", "parent").await;
        family.complete("root", "sink").await;
        assert_eq!(notes.all(), ["a=10<writer"]);
        assert_eq!(family.pending().await, ["c", "d", "sub~0~b"]);
        // The child did one step, and the two answers one each.
        assert_eq!(family.bench.steps.len(), 8);
    }
}

#[tokio::test]
async fn test_core_routes_parent_reply_through_bridge_and_signaler_while_child_waits() {
    for is_nested in [false, true] {
        let notes = Notes::default();
        let shape = Shape {
            is_nested,
            ..Shape::default()
        };
        let workflow = downstream(shape, &notes);
        workflow.run("go".to_owned()).await.unwrap();
        assert_eq!(open_requests(&workflow), ["a", "b"]);
        let result = workflow.resume().answer("a", 10_i64).await.unwrap();
        assert_eq!(notes.all(), ["parent=10", "bridge=10", "signaler=11"]);
        assert_eq!(result.outputs::<Value>(), [json!({"signal": 11})]);
        assert_eq!(open_requests(&workflow), ["b"]);
        let result = workflow.resume().answer("b", 11_i64).await.unwrap();
        assert_eq!(result.outputs::<Value>(), [json!({"child": 11})]);
    }
}

fn open_requests(workflow: &Workflow) -> Vec<String> {
    let requests = workflow.open_requests().into_iter();
    let mut ids: Vec<String> = requests.map(|request| request.request_id).collect();
    ids.sort();
    ids
}

#[tokio::test]
async fn test_downstream_failure_or_termination_does_not_dispatch_signaler() {
    for failure in ["child", "bridge", "terminated"] {
        let shape = Shape {
            has_two: true,
            ..Shape::default()
        };
        let (mut family, notes) = start(downstream, shape, "causal-root").await;
        for executor in ["seed", "parent", "writer"] {
            family.complete("root", executor).await;
        }
        family.reply("a", json!(10)).await;
        family.complete("root", "parent").await;
        let event = match failure {
            "child" => child_failed(&family, &child(0)),
            "bridge" => {
                let Todo::Activity { id, .. } = family.pick("root", "bridge") else {
                    panic!("the bridge is an activity");
                };
                failed(id, "downstream failure")
            }
            _ => terminated(),
        };
        family.feed("root", event).await;
        let turn = family.root();
        assert_eq!(turn.end == Some(End::Terminated), failure == "terminated");
        assert!(turn.end.is_some() && turn.todo.is_empty());
        assert_eq!(notes.all(), ["parent=10"]);
        if failure != "terminated" {
            assert!(matches!(turn.end, Some(End::Failed(_))));
            assert_eq!((turn.requests(), family.shown()), (vec![], &Value::Null));
        }
    }
}

#[tokio::test]
async fn test_direct_signal_control_preserves_wave_state_and_outputs() {
    for case in 0..16 {
        let shape = Shape {
            is_nested: case & 1 != 0,
            first: First::child_if(case & 2 != 0),
            has_two: true,
            ..Shape::default()
        };
        let (is_writer_first, is_child_before) = (case & 4 != 0, case & 8 != 0);
        let (mut family, notes) = start(mixed, shape, "mixed-root").await;
        family.complete("root", "seed").await;
        let owners = [owner(shape, 0), owner(shape, 1)];
        let paths = [owners[0].1.as_str(), owners[1].1.as_str()];
        for (instance, _) in &owners {
            family.complete(instance, "child").await;
        }
        if is_writer_first {
            family.complete("root", "writer").await;
            family.complete("root", "parent").await;
        } else {
            family.complete("root", "parent").await;
            family.reply("a", json!(10)).await;
            // The answer waits until the writer is done, too.
            assert_eq!(notes.all(), [""; 0]);
            family.complete("root", "writer").await;
        }
        family.complete("root", "sink").await;
        if is_writer_first {
            assert_eq!(family.pending().await, ["a", paths[0], paths[1]]);
            family.reply("a", json!("invalid")).await;
            family.complete("root", "parent").await;
            family.reply("a", json!(10)).await;
        }
        let handler = family.pick("root", "parent");
        let result = family.bench.perform("root", &handler).await;
        assert!(family.reply(paths[0], json!(11)).await);
        let only_second = json!({"sub": {"1": child(1)}});
        if is_child_before {
            // The child ends while the handler works, and that counts at once.
            family.complete(&owners[0].0, "child").await;
            assert_eq!(*family.shown(), only_second);
        }
        family.feed("root", result).await;
        family.complete("root", "sink").await;
        assert!(family.pending().await.contains(&"c".to_owned()));
        family.reply("c", json!(12)).await;
        family.complete("root", "parent").await;
        family.complete("root", "sink").await;
        if !is_child_before {
            family.complete(&owners[0].0, "child").await;
        }
        assert_eq!(family.pending().await, [paths[1]]);
        assert_eq!(*family.shown(), only_second);
        assert!(!family.reply(paths[0], json!(99)).await);
        family.reply(paths[1], json!(20)).await;
        family.complete(&owners[1].0, "child").await;

        let mut expected = vec![
            json!({"writer": 1}),
            json!({"sink": {"writer": 1}}),
            json!({"a": 10}),
            json!({"sink": {"a": 10}}),
            json!({"c": 12}),
            json!({"sink": {"c": 12}}),
            json!({"b": 20}),
        ];
        expected.insert(if is_child_before { 2 } else { 6 }, json!({"b": 11}));
        assert_eq!(outputs(family.root()), Value::Array(expected));
        let notes = notes.all().into_iter();
        let own: Vec<String> = notes.filter(|note| !note.starts_with('b')).collect();
        assert_eq!(own, ["a=10<writer", "c=12<reply"]);
    }
}

#[tokio::test]
async fn test_mixed_sdk_failure_does_not_schedule_or_run_a_pending_reply() {
    for failure in ["child", "activity", "terminated"] {
        let (mut family, notes) = start(mixed, Shape::default(), "mixed-root").await;
        for executor in ["seed", "parent", "writer", "sink"] {
            family.complete("root", executor).await;
        }
        family.complete(&child(0), "child").await;
        assert_eq!(family.pending().await, ["a", "sub~0~b"]);
        let event = match failure {
            "child" => child_failed(&family, &child(0)),
            "activity" => {
                family.reply("a", json!(10)).await;
                let Todo::Activity { id, .. } = family.pick("root", "parent") else {
                    panic!("the parent is an activity");
                };
                failed(id, "response failed")
            }
            _ => terminated(),
        };
        family.feed("root", event).await;
        let turn = family.root();
        assert!(turn.end.is_some() && turn.todo.is_empty());
        assert_eq!(notes.all(), [""; 0]);
        if failure != "terminated" {
            assert_eq!(turn.status["state"], "failed");
            assert_eq!((turn.requests(), family.shown()), (vec![], &Value::Null));
        }
    }
}

#[tokio::test]
async fn test_ready_sibling_wait_survives_parent_handler_and_child_completion() {
    let shape = Shape {
        has_sibling: true,
        ..Shape::default()
    };
    let (mut family, notes) = start(mixed, shape, "mixed-root").await;
    for executor in ["seed", "parent", "writer", "sink"] {
        family.complete("root", executor).await;
    }
    family.complete(&child(0), "child").await;
    family.reply("a", json!(10)).await;
    // The answer to the sibling comes while the first handler works. It waits, and does not get lost.
    family.reply("d", json!(13)).await;
    assert_eq!((family.open("root").len(), notes.all().len()), (1, 0));
    family.complete("root", "parent").await;
    family.complete("root", "sink").await;
    assert_eq!(notes.all(), ["a=10<writer"]);
    assert_eq!(family.pending().await, ["c", "d", "sub~0~b"]);
    family.reply("sub~0~b", json!(11)).await;
    family.complete(&child(0), "child").await;
    assert_eq!(family.pending().await, ["c", "d"]);
    assert_eq!(*family.shown(), Value::Null);
    family.complete("root", "parent").await;
    assert_eq!(notes.all(), ["a=10<writer", "b=11", "d=13<reply"]);
    family.complete("root", "sink").await;
    family.reply("c", json!(12)).await;
    family.complete("root", "parent").await;
    family.complete("root", "sink").await;
    assert!(matches!(family.root().end, Some(End::Completed(_))));
    assert_eq!(notes.all().last().unwrap(), "c=12<reply");
}

#[tokio::test]
async fn test_core_services_parent_and_child_requests_without_serializing_their_replies() {
    for is_nested in [false, true] {
        let notes = Notes::default();
        let shape = Shape {
            is_nested,
            ..Shape::default()
        };
        let workflow = mixed(shape, &notes);
        workflow.run("go".to_owned()).await.unwrap();
        assert_eq!(open_requests(&workflow), ["a", "b"]);
        let result = workflow.resume().answer("a", 10_i64).await.unwrap();
        assert!(result.outputs::<Value>().contains(&json!({"a": 10})));
        assert_eq!(open_requests(&workflow), ["b", "c"]);
        workflow.resume().answer("b", 11_i64).await.unwrap();
        workflow.resume().answer("c", 12_i64).await.unwrap();
        assert_eq!(notes.all(), ["a=10<writer", "b=11", "c=12<reply"]);
    }
}
