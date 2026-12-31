use agent_framework_workflows::{Context, Executor, Workflow, WorkflowBuilder};
use serde_json::{Value, json};

use crate::stage::{Notes, stage};

/// Sends its own name so many times, to `sink` or along its edges.
fn relay(id: &str, is_explicit: bool, times: usize) -> Executor {
    let name = id.to_owned();
    let run = move |_: Value, ctx: Context<Value>| {
        for _ in 0..times {
            if is_explicit {
                ctx.send_to("sink", json!(name));
            } else {
                ctx.send(json!(name));
            }
        }
        async { Ok(()) }
    };
    Executor::function(id, run).unwrap()
}

fn fanin(is_explicit: bool, times: usize, notes: &Notes) -> Workflow {
    let notes = notes.clone();
    let run = move |items: Vec<Value>, ctx: Context<(), Value>| {
        let seen = json!({"payload": items, "sources": ctx.source_ids()});
        notes.add(seen.clone());
        ctx.output(seen);
        async { Ok(()) }
    };
    let sink = Executor::function("sink", run).unwrap();
    let source = relay("source", false, 1);
    let (left, right) = (
        relay("left", is_explicit, 1),
        relay("right", is_explicit, times),
    );
    let build = WorkflowBuilder::new(&source).name("fanin-af");
    let build = build.output_from([&sink]).fan_out(&source, [&left, &right]);
    build.fan_in([&left, &right], &sink).build().unwrap()
}

#[tokio::test]
async fn test_af_registered_fanin_preserves_barrier_and_sources() {
    for is_explicit in [false, true] {
        for times in [0, 1] {
            let notes = Notes::default();
            let kept = notes.clone();
            let host = stage(move || fanin(is_explicit, times, &kept));

            host.run_root("fanin-af", &json!("go")).await;

            let both = json!({"payload": ["left", "right"], "sources": ["left", "right"]});
            let expected = vec![both; times];
            assert_eq!(host.outputs("root"), expected);
            assert_eq!(notes.all(), expected);
            let steps = host.log().steps.into_iter();
            let steps: Vec<Value> = steps
                .filter(|(name, _)| name == "dafx-fanin-af-sink")
                .map(|(_, input)| input["delivery"]["sources"].clone())
                .collect();
            assert_eq!(steps, vec![json!(["left", "right"]); times]);
        }
    }
}
