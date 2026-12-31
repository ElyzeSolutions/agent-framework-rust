//! Which executor gets a message, and what comes with it.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_core::types::{AgentResponse, Message};
use agent_framework_workflows::{
    AgentExecutor, AgentExecutorResponse, Condition, Context, Executor, Selection, SubWorkflow,
    Switch, Workflow, WorkflowBuilder,
};
use serde_json::{Value, json};

use crate::bench::{
    Bench, Todo, agent, answer_of, asker, both, branch, different, emitter, history, model, node,
    noted, relay, seen, single, wire_ids, wire_texts, with_id,
};

#[tokio::test]
async fn test_targeted_single_edge_still_evaluates_condition() {
    for (target, allowed) in [
        (None, false),
        (None, true),
        (Some("sink"), false),
        (Some("sink"), true),
    ] {
        let asked = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&asked);
        let (notes, ..) = both(move |notes| {
            let count = Arc::clone(&count);
            let condition = Condition::new("allowed", move |text: &String| {
                assert_eq!(text, "source");
                count.fetch_add(1, Ordering::SeqCst);
                allowed
            });
            let (source, sink) = (emitter("source", target, 1), noted("sink", notes));
            let build = WorkflowBuilder::new(&source).name("condition");
            build.edge_when(&source, &sink, condition).build().unwrap()
        })
        .await;
        let expected: &[&str] = if allowed {
            &["sink:source<source"]
        } else {
            &[]
        };
        assert_eq!(notes, expected);
        // One time in the memory. The scheduler reads the history again in each turn: that asks again, and routes nothing twice.
        assert!(asked.load(Ordering::SeqCst) >= 2);
    }
}

#[tokio::test]
async fn test_explicit_target_is_intersected_with_graph_selection() {
    for is_switch in [false, true] {
        for target in ["sink", "other"] {
            let (notes, ..) = both(move |notes| {
                let source = emitter("source", Some(target), 1);
                let (sink, other) = (noted("sink", notes), noted("other", notes));
                let build = WorkflowBuilder::new(&source).name("selection");
                let build = if is_switch {
                    let first = Condition::new("first", |_: &String| true);
                    build.switch(&source, Switch::new().case(first, &sink).otherwise(&other))
                } else {
                    let twice = Selection::new("twice", |_: &String, _: &[String]| {
                        vec!["sink".to_owned(), "sink".to_owned()]
                    });
                    build.fan_out_select(&source, [&sink, &other], twice)
                };
                build.build().unwrap()
            })
            .await;
            let expected: &[&str] = if target == "sink" {
                &["sink:source<source"]
            } else {
                &[]
            };
            assert_eq!(notes, expected);
        }
    }
}

#[tokio::test]
async fn test_explicit_target_does_not_create_an_edge() {
    let make = |notes: &_| {
        let source = emitter("source", Some("sink"), 1);
        let (relay, sink) = (relay("relay"), noted("sink", notes));
        let build = WorkflowBuilder::new(&source).name("off-graph");
        build.chain([&source, &relay, &sink]).build().unwrap()
    };
    let (notes, bench, turn) = both(make).await;
    assert_eq!(notes, [""; 0]);
    assert_eq!(turn.texts(), [""; 0]);
    assert_eq!(bench.steps, ["dafx-off-graph-source"]);
}

#[tokio::test]
async fn test_fanin_waits_for_every_source_and_preserves_source_ids() {
    for left_target in [None, Some("sink")] {
        for right_target in [None, Some("sink"), Some("other")] {
            for times in [0, 1] {
                let (notes, ..) = both(move |notes| {
                    let source = emitter("source", None, 1);
                    let (sink, other) = (noted("sink", notes), noted("other", notes));
                    let left = emitter("left", left_target, 2);
                    let right = emitter("right", right_target, times);
                    let build = WorkflowBuilder::new(&source).name("fanin");
                    let build = build.fan_out(&source, [&left, &right]);
                    let build = build.fan_in([&left, &right], &sink).edge(&right, &other);
                    build.build().unwrap()
                })
                .await;
                let mut expected = Vec::new();
                if times == 1 && right_target != Some("other") {
                    expected.push("sink:left+left+right<left,right");
                }
                if times == 1 && right_target != Some("sink") {
                    expected.push("other:right<right");
                }
                let mut notes = notes;
                notes.sort();
                expected.sort_unstable();
                assert_eq!(notes, expected);
            }
        }
    }
}

/// Two sources that join, and then an executor, an agent and an inner workflow that all get the joined list.
fn joined(client: &agent_framework_testkit::FakeClient) -> Workflow {
    let source = emitter("source", None, 1);
    let (left, right) = (emitter("left", None, 1), emitter("right", None, 1));
    let end =
        |id: &str| Executor::function(id, |_: Vec<String>, _: Context| async { Ok(()) }).unwrap();
    let child = SubWorkflow::new("child", &single("inner", &end("leaf")))
        .build()
        .unwrap();
    let mut build = WorkflowBuilder::new(&source).name("plural");
    build = build.fan_out(&source, [&left, &right]);
    for target in [&end("activity"), &node("agent", client), &child] {
        build = build.fan_in([&left, &right], target);
    }
    build.build().unwrap()
}

#[tokio::test]
async fn test_plural_sources_survive_all_task_metadata_and_sequential_agent_queue() {
    let client = model(&["done"]);
    let mut bench = Bench::new(move || joined(&client));
    let turn = bench.start("plural", "root", json!("go")).await;
    let turn = bench.step("root", turn.only()).await;
    let results = [
        bench.perform("root", &turn.todo[0]).await,
        bench.perform("root", &turn.todo[1]).await,
    ];
    let turn = bench.feed("root", results.into()).await;
    let [
        Todo::Activity { input, .. },
        Todo::Agent { input: agent, .. },
        Todo::Child { input: child, .. },
    ] = &*turn.todo
    else {
        panic!("three kinds of steps: {:?}", turn.todo);
    };
    assert_eq!(input["delivery"]["sources"], json!(["left", "right"]));
    assert_eq!(agent["message"], json!("left\nright"));
    assert_eq!(
        child["input"]["__subworkflow_input__"]["value"],
        json!(["left", "right"])
    );
    let turn = bench.go_on("root", turn).await;
    assert_eq!(turn.texts(), [""; 0]);
}

#[tokio::test]
async fn test_matcher_counts_occurrences_not_branch_copy_positions() {
    // The same message goes over two branches. The agent behind them gets it one time, and an equal one of another sender again.
    for id in [None, Some("same-id")] {
        for is_shared in [true, false] {
            let client = model(&["one", "two"]);
            let kept = client.clone();
            let mut bench = Bench::new(move || {
                let start = relay("start");
                let build = WorkflowBuilder::new(&start).name("matcher");
                let sink = node("sink", &kept);
                let pass = |id: &str| {
                    let run = |answer: AgentExecutorResponse,
                               ctx: Context<AgentExecutorResponse>| async move {
                        ctx.send(answer);
                        Ok(())
                    };
                    Executor::function(id, run).unwrap()
                };
                let build = if is_shared {
                    let seed = history("seed", vec![with_id("same", id)]);
                    let (left, right) = (pass("left"), pass("right"));
                    let build = build.edge(&start, &seed).fan_out(&seed, [&left, &right]);
                    build.edge(&left, &sink).edge(&right, &sink)
                } else {
                    let left = history("left", vec![with_id("same", id)]);
                    let right = history("right", vec![with_id("same", id)]);
                    let build = build.fan_out(&start, [&left, &right]);
                    build.edge(&left, &sink).edge(&right, &sink)
                };
                build.build().unwrap()
            });
            bench.run("matcher", "root", json!("go")).await;
            let of_both: Vec<_> = bench.asked.iter().map(|(_, input)| input).collect();
            let sent: Vec<_> = of_both.iter().flat_map(|input| wire_ids(input)).collect();
            assert_eq!(sent.len(), if is_shared { 1 } else { 2 }, "{of_both:?}");
            assert_eq!(different(&sent), sent.len());
        }
    }
}

#[tokio::test]
async fn test_distinct_equal_emissions_and_repeated_selection_keep_distinct_transport_ids() {
    for id in [None, Some("same-id")] {
        let mut bench = Bench::new(move || {
            let seed = history("seed", vec![with_id("equal", id), with_id("equal", id)]);
            let sink = AgentExecutor::new(agent("sink", &model(&["done"])));
            let sink = sink.id("sink").filter(|messages: Vec<Message>| {
                let places = [1, 0, 0].iter();
                places
                    .map(|place: &usize| messages[*place].clone())
                    .collect()
            });
            let sink = sink.build().unwrap();
            let build = WorkflowBuilder::new(&seed).name("multiplicity");
            build.edge(&seed, &sink).build().unwrap()
        });
        let turn = bench.run("multiplicity", "root", json!("go")).await;
        assert!(turn.end.is_some());
        let [(_, request)] = &*bench.asked else {
            panic!("one request: {:?}", bench.asked);
        };
        let equal = serde_json::to_value(with_id("equal", id)).unwrap();
        assert_eq!(request["contextMessages"], json!([equal, equal, equal]));
        assert_eq!(different(wire_ids(request)), 3);
    }
}

#[tokio::test]
async fn test_activity_join_keeps_ancestor_occurrence_through_agent_ingestion() {
    for is_shared in [false, true] {
        let client = model(&["first", "second"]);
        let kept = client.clone();
        let mut bench = Bench::new(move || {
            let seed = history("seed", vec![with_id("ancestor", Some("ancestor"))]);
            let joined = |priors: Vec<AgentExecutorResponse>| {
                let own = with_id("joined", Some("joined"));
                let mut talk: Vec<Message> = priors[0]
                    .full_conversation
                    .first()
                    .cloned()
                    .into_iter()
                    .collect();
                talk.extend(
                    priors
                        .iter()
                        .filter_map(|prior| prior.full_conversation.last().cloned()),
                );
                talk.push(own.clone());
                answer_of("join", AgentResponse::from(own), talk)
            };
            let join = Executor::builder("join")
                .on(move |prior: AgentExecutorResponse, ctx: Context<AgentExecutorResponse>| async move {
                    ctx.send(joined(vec![prior]));
                    Ok(())
                })
                .on(move |priors: Vec<AgentExecutorResponse>, ctx: Context<AgentExecutorResponse>| async move {
                    ctx.send(joined(priors));
                    Ok(())
                })
                .build()
                .unwrap();
            let sink = node("sink", &kept);
            let (left, right) = (branch("left"), branch("right"));
            let build = WorkflowBuilder::new(&seed).name("occurrence");
            let build = if is_shared {
                build
                    .fan_out(&seed, [&left, &right, &sink])
                    .fan_in([&left, &right], &join)
            } else {
                build.fan_out(&seed, [&left, &sink]).edge(&left, &join)
            };
            build.edge(&join, &sink).build().unwrap()
        });
        bench.run("occurrence", "root", json!("go")).await;
        let [(entity, first), (_, second)] = &*bench.asked else {
            panic!("two requests: {:?}", bench.asked);
        };
        assert_eq!(entity, "@dafx-occurrence-sink@root");
        assert_eq!(wire_texts(first), ["ancestor"]);
        let branches: &[&str] = if is_shared {
            &["left", "right", "joined"]
        } else {
            &["left", "joined"]
        };
        // The agent knows the ancestor already.
        assert_eq!(wire_texts(second), branches);
        let calls = seen(&client);
        for call in &calls {
            assert_eq!(
                call.iter()
                    .filter(|text| text.ends_with(":ancestor"))
                    .count(),
                1
            );
        }
        let mut ids = wire_ids(first);
        ids.extend(wire_ids(second));
        assert_eq!(
            (ids.len(), different(&ids)),
            (branches.len() + 1, branches.len() + 1)
        );
    }
}

#[tokio::test]
async fn test_public_hitl_rejection_keeps_request_pending_for_corrected_reply() {
    let mut bench = Bench::new(|| single("hitl-admission", &asker("gate", "approval")));
    let waiting = bench.run("hitl-admission", "root", json!("decision")).await;
    assert_eq!(waiting.requests(), ["approval"]);
    // Marks of another program are only data, and no text.
    for wrong in [
        json!({"__type__": "builtins:dict"}),
        json!({"__pickled__": "inert"}),
        Value::Null,
    ] {
        let turn = bench.answer("root", "approval", wrong).await;
        assert_eq!(turn.names(), ["dafx-hitl-admission-gate"]);
        assert_eq!(turn.requests(), ["approval"]);
        let turn = bench.go_on("root", turn).await;
        assert_eq!((turn.requests(), &turn.end), (vec!["approval"], &None));
        assert_eq!(
            turn.status["pending_requests"],
            waiting.status["pending_requests"]
        );
    }
    let turn = bench.answer("root", "approval", json!("yes")).await;
    let turn = bench.go_on("root", turn).await;
    assert_eq!(turn.texts(), ["decision=yes"]);
    assert_eq!(turn.requests(), [""; 0]);
    bench.same_after_restart("root", &turn).await;
}
