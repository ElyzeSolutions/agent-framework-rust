//! An answer that is too large to be kept.

use agent_framework_core::types::{AgentResponseUpdate, FinishReason};
use agent_framework_workflows::DataValue;
use serde_json::json;

use super::test_workflow_frame_buffer::update;
use super::{call, text};
use crate::support::Caller;
use crate::support::flows::{host, scripted, text_turn};
use crate::support::states::States;

fn caller(values: Vec<DataValue>, pause: Option<usize>, limit: usize) -> Caller {
    let make = move || scripted(values.clone(), pause);
    Caller::local(host(&States::default(), make, text_turn).stored_output(limit))
}

fn large() -> Vec<DataValue> {
    vec![DataValue::new("x".repeat(2048))]
}

#[tokio::test]
async fn test_long_streamed_answer_is_stored_as_one_frame_and_replays() {
    let words: Vec<String> = (0..200).map(|number| format!("word{number} ")).collect();
    let mut values: Vec<DataValue> = words
        .iter()
        .map(|word| DataValue::new(update(word)))
        .collect();
    values.push(DataValue::new(AgentResponseUpdate {
        finish_reason: Some(FinishReason::STOP),
        ..update("")
    }));
    for is_stream in [false, true] {
        let caller = call(&caller(values.clone(), None, 4096), "call-1");
        assert_eq!(caller.send(&text(is_stream)).await.outputs().len(), 201);
        let kept = caller.send(&text(is_stream)).await.outputs();
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0]["contents"][0]["text"], words.concat());
        assert_eq!(kept[1]["finish_reason"], "stop");
    }
}

#[tokio::test]
async fn test_turn_over_the_limit_completes_and_only_its_replay_is_unavailable() {
    for is_stream in [false, true] {
        let caller = caller(large(), None, 512);
        let first = call(&caller, "call-1");
        assert_eq!(
            first.send(&text(is_stream)).await.outputs(),
            ["x".repeat(2048)]
        );
        let again = first.send(&text(is_stream)).await;
        let message = again.assert_only(409, "replay_unavailable");
        assert!(message.contains("max_stored_output_bytes"));
        // The session goes on.
        let next = call(&caller, "call-2").send(&text(is_stream)).await;
        assert_eq!(next.outputs(), ["x".repeat(2048)]);
    }
}

#[tokio::test]
async fn test_pending_requests_stay_replayable_when_earlier_output_passes_the_limit() {
    for is_stream in [false, true] {
        let caller = caller(large(), Some(1), 512);
        let first = call(&caller, "call-1");
        let frames = first.send(&text(is_stream)).await.frames();
        let kinds: Vec<_> = frames.iter().map(|frame| &frame["type"]).collect();
        assert_eq!(kinds, ["output", "request_info"]);
        // A caller that lost the answer still learns what it must answer.
        let again = first.send(&text(is_stream)).await.frames();
        assert_eq!(again, frames[1..]);
        assert_eq!(again[0]["request_id"], "confirm");
        let reply = json!({"responses": {"confirm": true}, "stream": is_stream});
        let end = call(&caller, "call-2").send(&reply).await;
        assert_eq!(end.outputs(), ["confirmed:true"]);
    }
}

#[tokio::test]
async fn test_output_that_must_wait_for_the_commit_fails_the_turn_past_the_limit() {
    for is_stream in [false, true] {
        let reply = caller(large(), Some(0), 512).send(&text(is_stream)).await;
        let message = reply.assert_only(500, "invalid_workflow_output");
        assert!(message.contains("max_stored_output_bytes"));
    }
}
