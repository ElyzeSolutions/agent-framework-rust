//! Questions of a workflow from the first wait to the last answer.

use agent_framework_core::types::{Content, ContentKind, Message};
use agent_framework_durable::WorkflowClient;
use agent_framework_testkit::{FakeClient, answer, say};
use agent_framework_workflows::{
    Condition, Context, DataType, Executor, Selection, SubWorkflow, Workflow, WorkflowBuilder,
    WorkflowData,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::bench::{
    Bench, Board, Notes, Todo, Turn, both, gate, node, open, pass, permission, siblings, single,
};

/// Sends an answer and does all that comes after it.
async fn reply(bench: &mut Bench, request: &str, answer: Value) -> Turn {
    let turn = bench.answer("root", request, answer).await;
    bench.go_on("root", turn).await
}

#[tokio::test]
async fn test_recorded_type_controls_admission_before_broad_handler() {
    let (whole, text) = (i64::data_type(), String::data_type());
    let (yes, null) = (bool::data_type(), DataType::named("null"));
    for (kind, answer, is_right, correction) in [
        (&whole, json!(123), true, json!(456)),
        (&whole, json!(true), false, json!(456)),
        (&whole, json!("123"), false, json!(456)),
        (&whole, json!("no number"), false, json!(456)),
        (&whole, json!(1.0), false, json!(456)),
        (&whole, Value::Null, false, json!(456)),
        (&text, json!("123"), true, json!("corrected")),
        (&text, json!(123), false, json!("corrected")),
        (&yes, json!(false), true, json!(true)),
        (&yes, json!(0), false, json!(true)),
        (&yes, json!("true"), false, json!(true)),
        (&null, Value::Null, true, Value::Null),
        (&null, json!(false), false, Value::Null),
    ] {
        let (notes, kept, kind) = (Notes::default(), Notes::default(), kind.clone());
        let copy = kept.clone();
        let mut bench = Bench::new(move || gate(&kind, &copy));
        let first = bench.run("typed", "root", json!("go")).await;
        let turn = reply(&mut bench, "approval", answer.clone()).await;
        assert_eq!(turn.end.is_some(), is_right, "{answer}");
        if is_right {
            notes.add(answer.to_string());
        } else {
            assert_eq!(
                turn.status["pending_requests"],
                first.status["pending_requests"]
            );
            assert_eq!(kept.all(), [""; 0]);
            notes.add(correction.to_string());
            assert!(
                reply(&mut bench, "approval", correction)
                    .await
                    .end
                    .is_some()
            );
        }
        assert_eq!(kept.all(), notes.all());
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Choice {
    approved: bool,
    note: String,
}

impl WorkflowData for Choice {
    fn data_type() -> DataType {
        DataType::named("choice")
    }
}

#[tokio::test]
async fn test_declared_model_reconstructs_but_invalid_mapping_keeps_request() {
    let notes = Notes::default();
    let kept = notes.clone();
    let mut bench = Bench::new(move || {
        let notes = kept.clone();
        let gate = Executor::builder("gate")
            .on(|_: String, ctx: Context| {
                ctx.ask_with_id::<String, Choice>("approval", "decision".to_owned());
                async { Ok(()) }
            })
            .on_answer(move |_: String, choice: Choice, _: Context| {
                notes.add(format!("{choice:?}"));
                async { Ok(()) }
            });
        single("typed", &gate.build().unwrap())
    });
    let first = bench.run("typed", "root", json!("go")).await;
    for wrong in [
        json!({"approved": true}),
        json!({"__type__": "os:system"}),
        json!({"approved": true, "note": null}),
    ] {
        let turn = reply(&mut bench, "approval", wrong).await;
        assert_eq!(
            turn.status["pending_requests"],
            first.status["pending_requests"]
        );
    }
    reply(
        &mut bench,
        "approval",
        json!({"approved": true, "note": "123"}),
    )
    .await;
    assert_eq!(notes.all(), [r#"Choice { approved: true, note: "123" }"#]);
    assert_eq!(bench.steps.len(), 5);
}

#[tokio::test]
async fn test_ready_handler_runs_without_other_reply_and_old_wait_survives() {
    for (order, seen) in [
        (
            [("qA", "one"), ("qC", "more"), ("qB", "derived-one")],
            "qB,qC",
        ),
        ([("qB", "one"), ("qA", "one"), ("qC", "more")], "qA"),
    ] {
        let notes = Notes::default();
        let kept = notes.clone();
        let mut bench = Bench::new(move || siblings(&kept));
        let mut turn = bench.run("siblings", "root", json!("go")).await;
        assert_eq!(turn.requests(), ["qA", "qB"]);
        let mut expected = Vec::new();
        for (request, answer) in order {
            assert_eq!(turn.end, None);
            turn = reply(&mut bench, request, json!(answer)).await;
            expected.push(format!("{request}={answer}"));
            assert_eq!(notes.all(), expected);
            if expected.len() == 1 {
                assert_eq!(turn.requests().join(","), seen);
            }
            bench.same_after_restart("root", &turn).await;
        }
        assert!(turn.end.is_some());
    }
}

#[tokio::test]
async fn test_invalid_first_reply_does_not_block_valid_sibling_or_replace_its_wait() {
    let notes = Notes::default();
    let kept = notes.clone();
    let mut bench = Bench::new(move || siblings(&kept));
    bench.run("siblings", "root", json!("go")).await;
    let turn = reply(&mut bench, "qA", json!(123)).await;
    assert_eq!(
        (turn.requests(), notes.all()),
        (vec!["qA", "qB"], Vec::new())
    );
    reply(&mut bench, "qB", json!("independent")).await;
    reply(&mut bench, "qA", json!("fixed")).await;
    let turn = reply(&mut bench, "qC", json!("more")).await;
    assert!(turn.end.is_some());
    assert_eq!(notes.all(), ["qB=independent", "qA=fixed", "qC=more"]);
}

#[tokio::test]
async fn test_already_ready_sibling_reply_is_not_lost_during_handler_iteration() {
    let notes = Notes::default();
    let kept = notes.clone();
    let mut bench = Bench::new(move || siblings(&kept));
    bench.run("siblings", "root", json!("go")).await;
    let events = [("qA", "one"), ("qB", "already there")];
    let events = events.map(|(id, answer)| crate::bench::raised(id, &json!(answer)));
    let turn = bench.feed("root", events.into()).await;
    let turn = bench.go_on("root", turn).await;
    assert_eq!(notes.all(), ["qA=one", "qB=already there"]);
    assert_eq!(turn.requests(), ["qC"]);
    assert!(reply(&mut bench, "qC", json!("more")).await.end.is_some());
}

#[tokio::test]
async fn test_new_request_cannot_overwrite_an_unanswered_sibling() {
    let mut bench = Bench::new(|| {
        let seed = pass("seed");
        let (one, two) = (
            crate::bench::asker("a", "same"),
            crate::bench::asker("b", "same"),
        );
        let build = WorkflowBuilder::new(&seed).name("same");
        build.fan_out(&seed, [&one, &two]).build().unwrap()
    });
    let turn = bench.run("same", "root", json!("go")).await;
    assert!(
        turn.failure().contains("collides with an outstanding"),
        "{turn:?}"
    );
}

#[tokio::test]
async fn test_response_type_fields_in_data_never_select_a_constructor() {
    let notes = Notes::default();
    let kept = notes.clone();
    let mut bench = Bench::new(move || gate(&Value::data_type(), &kept));
    bench.run("typed", "root", json!("go")).await;
    let answer = json!({"response_type": "os:system", "type": "business", "value": 99});
    let turn = reply(&mut bench, "approval", answer.clone()).await;
    assert_eq!(notes.all(), [answer.to_string()]);
    assert_eq!(turn.outputs()[0].to_json().unwrap(), answer);
}

/// An inner workflow that runs two times, and asks each time with the same id.
fn child_loop(notes: &Notes, is_nested: bool) -> Workflow {
    let seed = Executor::function("seed", |_: String, ctx: Context<i64>| {
        ctx.send(1);
        async { Ok(()) }
    });
    let note = notes.clone();
    let gate = Executor::builder("gate")
        .on(|round: i64, ctx: Context<(), i64>| {
            ctx.ask_with_id::<i64, String>("approval", round);
            async { Ok(()) }
        })
        .on_answer(move |round: i64, answer: String, ctx: Context<(), i64>| {
            note.add(format!("{round}={answer}"));
            ctx.output(round);
            async { Ok(()) }
        });
    let mut inner = single("leaf-flow", &gate.build().unwrap());
    if is_nested {
        let leaf = SubWorkflow::new("leaf", &inner)
            .propagate_requests()
            .direct_output();
        inner = single("middle-flow", &leaf.build().unwrap());
    }
    let sub = SubWorkflow::new("sub", &inner)
        .propagate_requests()
        .build()
        .unwrap();
    let again = Executor::function("loop", |round: i64, ctx: Context<i64, i64>| {
        if round == 1 {
            ctx.send(2);
        } else {
            ctx.output(round);
        }
        async { Ok(()) }
    });
    let (seed, again) = (seed.unwrap(), again.unwrap());
    let build = WorkflowBuilder::new(&seed)
        .name("parent-flow")
        .output_from([&again]);
    let build = build.chain([&seed, &sub, &again]).edge(&again, &sub);
    build.max_iterations(24).build().unwrap()
}

#[tokio::test]
async fn test_repeated_child_retires_public_path_and_keeps_host_prefix_in_sync() {
    for is_nested in [false, true] {
        let notes = Notes::default();
        let kept = notes.clone();
        let mut bench = Bench::new(move || child_loop(&kept, is_nested));
        let start = bench.start("parent-flow", "root", json!("go")).await;
        let mut turn = bench.step("root", start.only()).await;
        for round in [0, 1] {
            let [
                Todo::Child {
                    id,
                    name,
                    instance,
                    input,
                },
            ] = &*turn.todo
            else {
                panic!("one inner run: {turn:?}");
            };
            let place = &input["input"]["__subworkflow_address__"];
            assert_eq!(place["request_path_prefix"], format!("sub~{round}~"));
            assert_eq!(place["root_instance_id"], "root");
            assert_eq!(
                turn.status["subworkflows"],
                json!({"sub": {round.to_string(): instance}})
            );

            let child = bench.start_as(name, instance, Some("root"), input).await;
            let mut leaf = (instance.clone(), child.clone());
            let mut outer = None;
            if is_nested {
                let Todo::Child {
                    id,
                    name,
                    instance: inner,
                    input,
                } = child.only().clone()
                else {
                    panic!("one inner run: {child:?}");
                };
                let place = &input["input"]["__subworkflow_address__"];
                assert_eq!(place["request_path_prefix"], format!("sub~{round}~leaf~0~"));
                let deepest = bench.start_as(&name, &inner, Some(instance), &input).await;
                leaf = (inner, deepest);
                outer = Some(id);
            }
            let asked = bench.go_on(&leaf.0, leaf.1).await;
            assert_eq!(asked.requests(), ["approval"]);
            let answered = bench
                .answer(&leaf.0, "approval", json!(format!("for {round}")))
                .await;
            let mut ended = bench.go_on(&leaf.0, answered).await;
            if let Some(id) = outer {
                let done = crate::bench::child_ended(id, &ended);
                ended = bench.feed(instance, vec![done]).await;
            }
            let done = crate::bench::child_ended(*id, &ended);
            let next = bench.feed("root", vec![done]).await;
            assert_eq!(next.status["subworkflows"], Value::Null);
            turn = bench.step("root", next.only()).await;
        }
        assert!(turn.end.is_some());
        assert_eq!(notes.all(), ["1=for 0", "2=for 1"]);
    }
}

#[tokio::test]
async fn test_global_child_ordinal_spans_other_nodes_and_supersteps() {
    let mut bench = Bench::new(|| {
        let inner = single("inner", &crate::bench::sink("leaf"));
        let of = |id: &str| SubWorkflow::new(id, &inner).build().unwrap();
        let (other, sub) = (of("other"), of("sub"));
        let twice = crate::bench::emitter("twice", None, 2);
        let build = WorkflowBuilder::new(&other).name("numbers");
        build.chain([&other, &twice, &sub]).build().unwrap()
    });
    let turn = bench.start("numbers", "root", json!("go")).await;
    let turn = bench.step("root", turn.only()).await;
    let turn = bench.step("root", turn.only()).await;
    let paths: Vec<&Value> = turn
        .todo
        .iter()
        .map(|todo| &todo.input()["input"]["__subworkflow_address__"]["request_path_prefix"])
        .collect();
    assert_eq!(paths, ["sub~1~", "sub~2~"]);
    let shown = &turn.status["subworkflows"]["sub"];
    assert_eq!(
        shown.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["1", "2"]
    );
}

#[tokio::test]
async fn test_old_slot_and_retired_path_never_route_to_current_child() {
    let child = agent_framework_durable::names::child_instance_id("root", "sub", 1).unwrap();
    for (runs, shown) in [
        (json!([child]), &[][..]),
        (json!({"1": child}), &["sub~1~approval"]),
    ] {
        let board = Board::family([
            (
                "root".to_owned(),
                None,
                json!({"subworkflows": {"sub": runs}}),
            ),
            (
                child.clone(),
                Some("root".to_owned()),
                json!({"pending_requests": [open("approval", "x")]}),
            ),
        ]);
        let client = WorkflowClient::new(board.clone(), "orders").unwrap();
        let error = client
            .answer("root", "sub~0~approval", true)
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("No active sub-workflow"),
            "{error}"
        );
        assert_eq!(board.raised().len(), 0);
        let requests = client.requests("root").await.unwrap();
        let requests: Vec<_> = requests.iter().map(|one| one.request_id.as_str()).collect();
        assert_eq!(requests, shown);
    }
}

/// An agent that asks these questions in its first turn, and ends in the second one.
fn asking(ids: &[&str]) -> FakeClient {
    let questions = ids.iter().map(|id| permission(id, id)).collect();
    FakeClient::new([answer(questions), say("done")])
}

fn approval(id: &str, is_approved: bool) -> Value {
    let call = Content::function_call(id, "delete_file", "{}");
    serde_json::to_value(Content::approval_response(id, is_approved, Some(call))).unwrap()
}

/// The ids and decisions in the second request to the agent.
fn decided(bench: &Bench) -> Vec<(String, bool)> {
    let [_, (_, request)] = &*bench.asked else {
        panic!("two requests: {:?}", bench.asked);
    };
    let messages: Vec<Message> =
        serde_json::from_value(request["contextMessages"].clone()).unwrap();
    let contents = messages.iter().flat_map(|message| &message.contents);
    let decisions = contents.map(|content| match &content.kind {
        ContentKind::ApprovalResponse(response) => (response.id.clone(), response.approved),
        other => panic!("only decisions: {other:?}"),
    });
    decisions.collect()
}

#[tokio::test]
async fn test_agent_approval_ledger_still_waits_for_every_approval() {
    let many: Vec<String> = (0..12).map(|number| format!("approval-{number}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    for order in [vec!["first", "second"], vec!["second", "first"], many] {
        let mut asked = order.clone();
        asked.sort_unstable();
        let client = asking(&asked);
        let mut bench = Bench::new(move || single("approvals", &node("agent", &client)));
        let mut turn = bench.run("approvals", "root", json!("go")).await;
        assert_eq!(turn.requests(), asked);
        for id in &order {
            assert_eq!((bench.asked.len(), &turn.end), (1, &None));
            turn = reply(&mut bench, id, approval(id, true)).await;
        }
        assert!(turn.end.is_some());
        let expected: Vec<_> = order.iter().map(|id| ((*id).to_owned(), true)).collect();
        assert_eq!(decided(&bench), expected);
    }
}

#[tokio::test]
async fn test_public_agent_invalid_approval_remains_pending_and_correctable() {
    let wrong = [
        json!("yes"),
        json!({"type": "text", "text": "yes"}),
        json!({"type": "function_result", "call_id": "a", "result": "yes"}),
        json!({"type": "function_approval_request", "id": "a"}),
        json!({"type": "function_approval_response", "id": "b", "approved": true}),
        json!({"type": "function_approval_response", "approved": true}),
        json!({"type": "function_approval_response", "id": "a"}),
        Value::Null,
    ];
    for wrong in wrong {
        for order in [["a", "b"], ["b", "a"]] {
            let client = asking(&["a", "b"]);
            let mut bench = Bench::new(move || single("approvals", &node("agent", &client)));
            let first = bench.run("approvals", "root", json!("go")).await;
            for _ in 0..2 {
                let turn = reply(&mut bench, "a", wrong.clone()).await;
                assert_eq!(
                    turn.status["pending_requests"],
                    first.status["pending_requests"]
                );
                assert_eq!((bench.asked.len(), &turn.end), (1, &None), "{wrong}");
            }
            let turn = reply(&mut bench, order[0], approval(order[0], order[0] == "b")).await;
            assert_eq!(turn.requests(), [order[1]]);
            let turn = reply(&mut bench, order[1], approval(order[1], order[1] == "b")).await;
            assert!(turn.end.is_some());
            let expected = order.map(|id| (id.to_owned(), id == "b"));
            assert_eq!(decided(&bench), expected);
        }
    }
}

/// Sends a text and a number.
fn word_and_number(to: Option<[&'static str; 2]>) -> Executor {
    let run = move |_: String, ctx: Context<(String, i64)>| {
        let (word, number) = ("word".to_owned(), 123_i64);
        if let Some([first, second]) = to {
            ctx.send_to(first, word);
            ctx.send_to(second, number);
        } else {
            ctx.send(word);
            ctx.send(number);
        }
        async { Ok(()) }
    };
    Executor::function("seed", run).unwrap()
}

fn taking<T: WorkflowData + std::fmt::Display>(id: &'static str, notes: &Notes) -> Executor {
    let notes = notes.clone();
    Executor::function(id, move |value: T, _: Context| {
        notes.add(format!("{id}:{value}"));
        async { Ok(()) }
    })
    .unwrap()
}

#[tokio::test]
async fn test_heterogeneous_routing_skips_nonhandlers_before_edge_condition() {
    for kind in ["single", "fanout", "selection"] {
        for to in [None, Some(["text", "number"])] {
            let (notes, bench, _) = both(move |notes| {
                let seed = word_and_number(to);
                let (text, number) = (
                    taking::<String>("text", notes),
                    taking::<i64>("number", notes),
                );
                let build = WorkflowBuilder::new(&seed).name("mixed");
                let build = match kind {
                    "single" => {
                        // A number would be an error of this condition.
                        let is_word = Condition::new("is_word", |word: &String| word == "word");
                        build.edge_when(&seed, &text, is_word).edge(&seed, &number)
                    }
                    "fanout" => build.fan_out(&seed, [&text, &number]),
                    _ => {
                        let all = Selection::new("all", |_: &Value, all: &[String]| all.to_vec());
                        build.fan_out_select(&seed, [&text, &number], all)
                    }
                };
                build.build().unwrap()
            })
            .await;
            assert_eq!(notes, ["text:word", "number:123"], "{kind}");
            assert_eq!(bench.steps.len(), 3);
        }
    }
}

#[tokio::test]
async fn test_fanin_eligibility_uses_list_payload_not_individual_item() {
    let make = |notes: &Notes| {
        let seed = pass("seed");
        let source = |id: &'static str| {
            let run = move |_: String, ctx: Context<(String, i64)>| {
                ctx.send(123_i64);
                ctx.send(id.to_owned());
                async { Ok(()) }
            };
            Executor::function(id, run).unwrap()
        };
        let (left, right) = (source("left"), source("right"));
        let sink = crate::bench::noted("sink", notes);
        let build = WorkflowBuilder::new(&seed).name("fanin-types");
        let build = build
            .fan_out(&seed, [&left, &right])
            .fan_in([&left, &right], &sink);
        build.build().unwrap()
    };
    let (notes, ..) = both(make).await;
    assert_eq!(notes, ["sink:left+right<left,right"]);
}
