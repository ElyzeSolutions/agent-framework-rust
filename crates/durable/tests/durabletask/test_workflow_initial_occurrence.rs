//! The first message of a run has an id, so an agent gets it one time.

use agent_framework_workflows::{
    AgentExecutorResponse, Condition, Context, Executor, WorkflowBuilder,
};
use serde_json::json;

use crate::bench::{Bench, Notes, model, node, seen, wire_ids, wire_texts};

#[tokio::test]
async fn test_nonempty_initial_string_keeps_occurrence_receipt_when_cycle_returns() {
    let (first, second) = (model(&["one", "three"]), model(&["two"]));
    let kept = (first.clone(), second.clone());
    let mut bench = Bench::new(move || {
        let (first, second) = (node("first", &kept.0), node("second", &kept.1));
        let is_first = Condition::new("is_first", |answer: &AgentExecutorResponse| {
            answer.agent_response.text() == "one"
        });
        let build = WorkflowBuilder::new(&first)
            .name("initial-cycle")
            .output_from([&first]);
        let build = build
            .edge_when(&first, &second, is_first)
            .edge(&second, &first);
        build.build().unwrap()
    });
    let turn = bench.run("initial-cycle", "root", json!("go")).await;
    assert!(turn.end.is_some());
    let [(_, start), (_, between), (_, again)] = &*bench.asked else {
        panic!("three requests: {:?}", bench.asked);
    };
    let [id] = *wire_ids(start) else {
        panic!("one message: {start}");
    };
    assert!(wire_ids(between).contains(&id));
    assert!(!wire_ids(again).contains(&id));
    assert_eq!(wire_texts(again), ["two"]);
    for call in seen(&first) {
        assert_eq!(call.iter().filter(|text| *text == "user:go").count(), 1);
    }
}

#[tokio::test]
async fn test_nonagent_initial_string_and_loop_messages_stay_raw() {
    let notes = Notes::default();
    let kept = notes.clone();
    let mut bench = Bench::new(move || {
        let notes = kept.clone();
        let raw = move |text: String, ctx: Context<String, String>| {
            notes.add(text.clone());
            if text == "go" {
                ctx.send("back".to_owned());
            } else {
                ctx.output(text);
            }
            async { Ok(()) }
        };
        let raw = Executor::function("raw", raw).unwrap();
        let back = crate::bench::pass("back");
        let build = WorkflowBuilder::new(&raw)
            .name("raw-cycle")
            .output_from([&raw]);
        build.edge(&raw, &back).edge(&back, &raw).build().unwrap()
    });
    let turn = bench.run("raw-cycle", "root", json!("go")).await;
    assert_eq!(turn.texts(), ["back"]);
    assert_eq!(notes.all(), ["go", "back"]);
}
