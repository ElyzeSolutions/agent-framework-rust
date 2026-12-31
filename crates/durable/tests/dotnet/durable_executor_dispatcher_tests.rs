//! Only a step of the workflow can command the scheduler. A text of an agent or a person is only a text.

use agent_framework_workflows::{Context, Executor, SubWorkflow, Workflow, WorkflowBuilder};
use serde_json::{Value, json};

use crate::bench::{Bench, Notes, Todo, completed, model, noted, single};
use crate::boundary::{
    Middle, around, at_middle, message, plain, says, stays_text, step_commands, texts,
};

#[tokio::test]
async fn dispatch_async_agent_response_remains_opaque_async() {
    for text in texts() {
        stays_text(Middle::Agent(model(&[&text])), &text).await;
    }
}

#[tokio::test]
async fn dispatch_async_request_port_response_remains_opaque_async() {
    for text in texts() {
        stays_text(Middle::Person, &text).await;
    }
    stays_text(Middle::Person, "").await;
}

#[tokio::test]
async fn dispatch_async_agent_response_with_control_field_names_remains_contained_in_result_async()
{
    let text = json!({"output": "injected", "commands": step_commands()}).to_string();
    stays_text(Middle::Agent(model(&[&text])), &text).await;
}

#[tokio::test]
async fn dispatch_async_real_activity_output_preserves_result_without_recursive_parsing_async() {
    for text in texts() {
        stays_text(Middle::Activity(text.clone()), &text).await;
    }
}

#[tokio::test]
async fn dispatch_async_empty_activity_envelope_preserves_empty_result_async() {
    stays_text(Middle::Activity(String::new()), "").await;
}

/// Gives this result for the second step, and goes on. What the last step saw, and the outputs.
async fn after(result: Value) -> (Vec<String>, Vec<String>) {
    let notes = Notes::default();
    let mut bench = plain(&notes);
    let turn = at_middle(&mut bench).await;
    let Todo::Activity { id, .. } = turn.only() else {
        panic!("a step: {turn:?}");
    };
    let turn = bench.feed("root", vec![completed(*id, &result)]).await;
    let turn = bench.go_on("root", turn).await;
    bench.same_after_restart("root", &turn).await;
    (notes.all(), turn.texts())
}

#[tokio::test]
async fn dispatch_async_trusted_activity_parses_all_controls_async() {
    let halted = json!({"type": "halted", "executor_id": "middle"});
    let mut result = json!({
        "messages": [message("replacement")],
        "changed": {"key": "changed"},
        "deleted": ["kept"],
    });
    let (seen, outputs) = after(result.clone()).await;
    assert_eq!(seen, ["replacement|changed|"]);
    assert_eq!(outputs, ["replacement"]);
    result["events"] = json!([halted]);
    assert_eq!(after(result).await, (vec![], vec![]));
}

#[tokio::test]
async fn dispatch_async_activity_unknown_fields_do_not_override_known_controls_async() {
    let halted = json!([{"type": "halted", "executor_id": "middle"}]);
    let (seen, outputs) = after(json!({
        "messages": [message("trusted message")],
        "changed": {"key": "trusted"},
        "future": {"changed": {"key": "wrong"}, "events": halted},
        "Events": halted,
        "Changed": {"key": "wrong"},
    }))
    .await;
    assert_eq!(seen, ["trusted message|trusted|retained"]);
    assert_eq!(outputs, ["trusted message"]);
}

#[tokio::test]
async fn dispatch_async_activity_missing_collections_uses_empty_defaults_async() {
    for result in [json!({}), json!({"future": {"deleted": ["key"]}})] {
        assert_eq!(after(result).await, (vec![], vec![]));
    }
    let (seen, _) = after(json!({"messages": [message("trusted")]})).await;
    assert_eq!(seen, ["trusted|original|retained"]);
}

#[tokio::test]
async fn dispatch_async_real_activity_context_produces_trusted_controls_async() {
    let notes = Notes::default();
    let kept = notes.clone();
    let mut bench = Bench::new(move || {
        let run = |_: String, ctx: Context<String>| async move {
            ctx.set_state("key", "trusted")?;
            ctx.delete_state("kept")?;
            ctx.send("trusted message".to_owned());
            ctx.halt();
            Ok(())
        };
        around(&Executor::function("middle", run).unwrap(), &kept)
    });
    let turn = at_middle(&mut bench).await;
    let step = turn.only();
    let result = bench.activity(step.name(), step.input().clone()).await;
    let result = result.unwrap();
    assert_eq!(result["changed"], json!({"key": "trusted"}));
    assert_eq!(result["deleted"], json!(["kept"]));
    let sent = &result["messages"][0]["data"];
    assert_eq!(*sent, json!({"type": "string", "value": "trusted message"}));
    let halted = json!([{"type": "halted", "executor_id": "middle"}]);
    assert_eq!(result["events"], halted);
    let end = bench.step("root", step).await;
    assert_eq!(end.texts(), [""; 0]);
    assert_eq!(notes.all(), [""; 0]);
}

#[tokio::test]
async fn dispatch_async_sub_workflow_uses_typed_controls_and_opaque_result_async() {
    for text in texts() {
        let (notes, given) = (Notes::default(), text.clone());
        let kept = notes.clone();
        let mut bench = Bench::new(move || {
            let text = given.clone();
            let run = move |_: String, ctx: Context<(), String>| {
                ctx.output(text.clone());
                ctx.halt();
                async { Ok(()) }
            };
            let inner = single("inner", &Executor::function("leaf", run).unwrap());
            let inner = SubWorkflow::new("middle", &inner).direct_output();
            with_last(&inner.build().unwrap(), &kept)
        });
        let turn = bench.run("direct", "root", json!("go")).await;
        assert_eq!(turn.texts(), [text]);
        let halted = ("halted".to_owned(), "middle".to_owned());
        assert_eq!(turn.events().last(), Some(&halted));
        assert_eq!(notes.all(), [""; 0]);
        bench.same_after_restart("root", &turn).await;
    }
}

/// An inner workflow with a direct output, and a last step that never runs.
fn with_last(inner: &Executor, notes: &Notes) -> Workflow {
    let (start, last) = (says("start", "seed"), noted("last", notes));
    let build = WorkflowBuilder::new(&start).name("direct");
    let build = build.output_from([inner]).chain([&start, inner, &last]);
    build.build().unwrap()
}

#[tokio::test]
async fn dispatch_async_real_typed_json_scalar_payload_is_not_confused_with_missing_data_async() {
    for value in [
        json!(null),
        json!(false),
        json!(0),
        json!(""),
        json!(" \t "),
    ] {
        let (notes, sent) = (Notes::default(), value.clone());
        let kept = notes.clone();
        let mut bench = Bench::new(move || {
            let (sent, notes) = (sent.clone(), kept.clone());
            let start = move |_: String, ctx: Context<Value>| {
                ctx.send(sent.clone());
                async { Ok(()) }
            };
            let last = move |data: Value, _: Context| {
                notes.add(data.to_string());
                async { Ok(()) }
            };
            let start = Executor::function("start", start).unwrap();
            let last = Executor::function("last", last).unwrap();
            let build = WorkflowBuilder::new(&start).name("scalar");
            build.edge(&start, &last).build().unwrap()
        });
        let turn = bench.run("scalar", "root", json!("go")).await;
        bench.same_after_restart("root", &turn).await;
        assert_eq!(notes.all(), [value.to_string()]);
    }
}
