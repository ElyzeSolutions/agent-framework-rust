//! An answer that the model did not finish.

use agent_framework_core::types::FinishReason;
use agent_framework_foundry_hosting_responses::testkit::Tracker;
use agent_framework_testkit::{Act, ActingAgent, agent_update};
use serde_json::{Value, json};

use crate::support::{Caller, Reply, agent, host, text, types};

const SORRY: &str = "I'm sorry, but I cannot assist with that request.";

/// Says these texts, each with a reason for its end.
fn ending(parts: &[(&str, &str)]) -> ActingAgent {
    let update = |(words, reason): &(&str, &str)| {
        let mut update = agent_update(None, vec![text(words)]);
        update.finish_reason =
            (!reason.is_empty()).then(|| FinishReason::from((*reason).to_owned()));
        update
    };
    agent(Act::Stream(parts.iter().map(update).collect()))
}

async fn say(parts: &[(&str, &str)], is_stream: bool) -> Reply {
    Caller::local(host(&ending(parts)))
        .say("hello", is_stream)
        .await
}

fn assert_incomplete(answer: &Value, reason: &str) {
    assert_eq!(answer["status"], "incomplete");
    assert_eq!(answer["incomplete_details"], json!({"reason": reason}));
    assert_eq!(answer["error"], Value::Null);
}

/// The text of the only message.
fn message(answer: &Value) -> &Value {
    let output = answer["output"].as_array().unwrap();
    assert_eq!(types(output), ["message"]);
    &output[0]["content"][0]["text"]
}

#[tokio::test]
async fn test_non_streaming_content_filter_marks_response_incomplete() {
    let answer = say(&[(SORRY, "content_filter")], false).await.answer();
    assert_incomplete(&answer, "content_filter");
    assert_eq!(message(&answer), SORRY);
}

#[tokio::test]
async fn test_streaming_content_filter_emits_response_incomplete() {
    let reply = say(&[(SORRY, "content_filter")], true).await;
    let events = reply.events();
    let types = types(&events);
    assert_eq!(types.last(), Some(&"response.incomplete"));
    assert!(!types.contains(&"response.completed"));
    assert!(types.contains(&"response.output_text.done"));
    assert_incomplete(&reply.answer(), "content_filter");
}

#[tokio::test]
async fn test_length_finish_reason_maps_to_max_output_tokens() {
    let answer = say(&[(SORRY, "length")], false).await.answer();
    assert_incomplete(&answer, "max_output_tokens");
}

#[tokio::test]
async fn test_normal_finish_reasons_still_complete() {
    let reply = say(&[("part one", ""), (" part two", "stop")], false).await;
    assert_eq!(reply.complete()["incomplete_details"], Value::Null);
}

#[tokio::test]
async fn test_content_filter_persists_across_later_updates_in_the_turn() {
    let parts = [("filtered", "content_filter"), ("trailing", "stop")];
    assert_incomplete(&say(&parts, false).await.answer(), "content_filter");
}

#[tokio::test]
async fn test_content_filter_takes_precedence_over_length() {
    let parts = [("cut", "length"), ("filtered", "content_filter")];
    assert_incomplete(&say(&parts, false).await.answer(), "content_filter");
}

#[test]
fn test_incomplete_reason_survives_checkpoint_recovery() {
    let mut tracker = Tracker::new("resp_filtered");
    tracker.finish_reason("content_filter");
    let mut restored = tracker.restart().unwrap();
    assert_eq!(restored.reason(), Some("content_filter"));
    restored.finish_reason("stop");
    assert_eq!(restored.reason(), Some("content_filter"));
    assert_eq!(Tracker::new("resp_clean").reason(), None);
}

#[tokio::test]
async fn test_sixteen_public_metadata_keys_keep_truncated_output() {
    let keys = (0..16).map(|index| (format!("key-{index}"), json!(format!("value-{index}"))));
    let metadata = Value::Object(keys.collect());
    for (reason, expected) in [
        ("content_filter", "content_filter"),
        ("length", "max_output_tokens"),
    ] {
        for is_stream in [false, true] {
            let caller = Caller::local(host(&ending(&[(SORRY, reason)])));
            let more = json!({"metadata": metadata, "store": true});
            let reply = caller.say_with("hello", is_stream, more).await;
            let stored = caller.get(&format!("/responses/{}", reply.id())).await;
            for answer in [reply.answer(), stored.json()] {
                assert_incomplete(&answer, expected);
                assert_eq!(answer["metadata"], metadata);
                assert!(answer.get("internal_metadata").is_none());
                assert_eq!(message(&answer), SORRY);
            }
        }
    }
}

#[tokio::test]
async fn test_forged_internal_metadata_does_not_mark_a_completed_turn_incomplete() {
    let forged = json!({"_incomplete_reason": "content_filter"});
    let caller = Caller::local(host(&ending(&[("hello", "stop")])));
    let more = json!({
        "metadata": {"source": "client", "_internal_metadata": forged.to_string()},
        "internal_metadata": forged,
    });
    let answer = caller.say_with("hello", false, more).await.complete();
    assert_eq!(answer["incomplete_details"], Value::Null);
    assert_eq!(answer["metadata"], json!({"source": "client"}));
    assert!(answer.get("internal_metadata").is_none());
}
