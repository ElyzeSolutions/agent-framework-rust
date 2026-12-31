//! Text and reasoning of a workflow.

use agent_framework_core::types::Content;
use agent_framework_workflows::{Context, Executor, Workflow, WorkflowBuilder};

use crate::support::workflow::{
    Open, deltas, go, place, place_of, response, say, show, starts, update, yields,
};
use crate::support::*;
use agent_framework_ag_ui::AgUiWorkflow;

fn reasoning(events: &Value) -> Value {
    each(&of_type(events, "REASONING_MESSAGE_CONTENT"), "delta")
}

/// The first executor thinks aloud, and the second one gives the answer.
fn thinks_then_says(
    thought: agent_framework_workflows::DataValue,
    answer: &'static str,
) -> AgUiWorkflow {
    let thinker = starts("thinker", move |ctx| {
        ctx.output(thought.clone());
        ctx.send("go".to_owned());
        async { Ok(()) }
    });
    let thinker = thinker.build().unwrap();
    let finalizer = Executor::function(
        "finalizer",
        move |_: String, ctx: Context<(), String>| async move {
            ctx.output(answer.to_owned());
            Ok(())
        },
    );
    let finalizer = finalizer.unwrap();
    let workflow = WorkflowBuilder::new(&thinker)
        .output_from([&finalizer])
        .intermediate_from([&thinker])
        .edge(&thinker, &finalizer);
    AgUiWorkflow::new(workflow.build().unwrap())
}

/// A workflow in which all outputs are thoughts.
fn only_thinks<F, R>(act: F) -> AgUiWorkflow
where
    F: Fn(Open) -> R + Send + Sync + 'static,
    R: Future<Output = agent_framework_workflows::HandlerResult> + Send + 'static,
{
    let thinker = starts("thinker", act).build().unwrap();
    let workflow: Workflow = WorkflowBuilder::new(&thinker)
        .output_from::<&Executor>([])
        .intermediate_from([&thinker])
        .build()
        .unwrap();
    AgUiWorkflow::new(workflow)
}

#[tokio::test]
async fn test_workflow_run_maps_custom_and_text_events() {
    let workflow = show(starts("start", |ctx| async move {
        ctx.emit(
            "custom_progress",
            agent_framework_workflows::DataValue::json(json!({"progress": 10})),
        );
        ctx.output("Hello workflow".to_owned());
        Ok(())
    }));
    let events = go(&workflow).await;
    for kind in [
        "RUN_STARTED",
        "CUSTOM",
        "TEXT_MESSAGE_CONTENT",
        "STEP_STARTED",
        "STEP_FINISHED",
        "RUN_FINISHED",
    ] {
        has_type(&events, kind);
    }
    let progress = custom(&events, "custom_progress");
    assert_eq!(each(&progress, "value"), json!([{"progress": 10}]));
}

#[tokio::test]
async fn test_workflow_run_maps_intermediate_text_to_reasoning_events() {
    let workflow = thinks_then_says(say("Analyzing the problem..."), "Here's my answer!");
    let events = go(&workflow).await;
    assert_eq!(reasoning(&events), json!(["Analyzing the problem..."]));
    assert_eq!(custom(&events, "intermediate"), json!([]));
    assert_eq!(deltas(&events), json!(["Here's my answer!"]));
}

/// The protected value of a thought goes to the screen, and a call in the middle stays a call.
#[tokio::test]
async fn test_as_reasoning_content_preserves_protected_data() {
    let thought = content(
        &json!({"type": "text_reasoning", "text": "thinking", "protected_data": "enc-blob"}),
    );
    let workflow = only_thinks(move |ctx| {
        ctx.output(thought.clone());
        ctx.output(content(&call("tool", "c1", json!({}))));
        async { Ok(()) }
    });
    let events = go(&workflow).await;
    assert_eq!(reasoning(&events), json!(["thinking"]));
    let protected = first(&events, "REASONING_ENCRYPTED_VALUE");
    assert_eq!(protected["encryptedValue"], "enc-blob");
    let started = first(&events, "TOOL_CALL_START");
    assert_eq!(started["toolCallId"], "c1");
}

#[tokio::test]
async fn test_workflow_run_closes_reasoning_before_run_finished() {
    let workflow = only_thinks(|ctx| async move {
        ctx.output("Thinking, but no final answer...".to_owned());
        Ok(())
    });
    let events = go(&workflow).await;
    has_type(&events, "REASONING_END");
    let last = types(&events)
        .iter()
        .rposition(|kind| kind.contains("REASONING"));
    assert!(last.unwrap() < place_of(&events, "RUN_FINISHED"));
}

#[tokio::test]
async fn test_workflow_run_closes_reasoning_before_request_info() {
    let workflow = only_thinks(|ctx| async move {
        ctx.output("Thinking before I ask...".to_owned());
        ctx.ask_with_id::<_, String>("approval-1", "Need approval".to_owned());
        Ok(())
    });
    let events = go(&workflow).await;
    has_type(&events, "REASONING_END");
    let last = types(&events)
        .iter()
        .rposition(|kind| kind.contains("REASONING"));
    assert!(last.unwrap() < place(&events, "TOOL_CALL_START", "approval-1"));
}

#[tokio::test]
async fn test_workflow_run_roleless_intermediate_update_becomes_reasoning() {
    let thought = update(&said("Role-less thought"), None);
    let events = go(&thinks_then_says(thought, "Done.")).await;
    assert_eq!(reasoning(&events), json!(["Role-less thought"]));
    assert_eq!(custom(&events, "workflow_output"), json!([]));
}

const REPLACED: &str = "Order Agent: Got it. I submitted the replacement request.";

#[tokio::test]
async fn test_workflow_run_agent_response_output_uses_latest_assistant_message_only() {
    let answer = response(&json!([
        {"role": "user", "contents": said("My order arrived damaged")},
        {"role": "assistant", "contents": said(REPLACED)},
    ]));
    assert_eq!(deltas(&go(&yields(vec![answer])).await), json!([REPLACED]));
}

#[tokio::test]
async fn test_workflow_run_skips_duplicate_text_from_conversation_snapshot() {
    let answer = response(&json!([
        {"role": "user", "contents": said("standard")},
        {"role": "assistant", "contents": said(REPLACED)},
    ]));
    let events = go(&yields(vec![say(REPLACED), answer])).await;
    assert_eq!(deltas(&events), json!([REPLACED]));
}

#[tokio::test]
async fn test_workflow_run_skips_consecutive_duplicate_text_outputs() {
    let text = "Order Agent: Replacement processed. Case complete.";
    let events = go(&yields(vec![say(text), say(text)])).await;
    assert_eq!(deltas(&events), json!([text]));
}

#[tokio::test]
async fn test_workflow_run_skips_final_snapshot_when_streamed_chunks_already_match() {
    let (one, two) = (
        "Your replacement request for order 28939393 has been submitted with expedited shipping, ",
        "as you requested.\n\nCase complete.",
    );
    let answer = response(&json!([
        {"role": "user", "contents": said("My order is 28939393.")},
        {"role": "assistant", "contents": said(&format!("{one}{two}"))},
    ]));
    let events = go(&yields(vec![say(one), say(two), answer])).await;
    assert_eq!(deltas(&events), json!([one, two]));
}

#[tokio::test]
async fn test_workflow_run_request_info_closes_open_text_message() {
    let workflow = show(starts("requester", |ctx| async move {
        ctx.output("Please confirm this action.".to_owned());
        ctx.ask_with_id::<_, String>("approval-1", "Need approval".to_owned());
        Ok(())
    }));
    let events = go(&workflow).await;
    let end = place_of(&events, "TEXT_MESSAGE_END");
    assert!(place_of(&events, "TEXT_MESSAGE_CONTENT") < end);
    assert!(end < place(&events, "TOOL_CALL_START", "approval-1"));
}

#[tokio::test]
async fn test_workflow_run_usage_content_emits_custom_usage_event() {
    let usage = json!({"input_token_count": 12, "output_token_count": 6, "total_token_count": 18});
    let usage: Content = content(&json!({"type": "usage", "usage_details": usage}));
    let workflow = show(starts("usage", move |ctx| {
        ctx.output(usage.clone());
        async { Ok(()) }
    }));
    let usage = custom(&go(&workflow).await, "usage");
    assert_eq!(len(&usage), 1);
    let value = &usage[0]["value"];
    assert_eq!(value["input_token_count"], 12);
    assert_eq!(value["output_token_count"], 6);
    assert_eq!(value["total_token_count"], 18);
}
