//! What a caller writes on an answer, and what only the host writes there.

use agent_framework_core::types::JsonMap;
use agent_framework_foundry_hosting_responses::testkit::Tracker;
use serde_json::{Value, json};

use crate::support::{Caller, host, map, says};

const REASON: &str = "_incomplete_reason";
const RECOVERY: &str = "_recovery_state";

fn request(metadata: &Value) -> JsonMap {
    map(json!({"input": "Hi", "metadata": metadata}))
}

fn fresh(metadata: &Value) -> Tracker {
    Tracker::of_request("resp_1", request(metadata), None).unwrap()
}

/// Notes of a caller that look like the ones of the host.
fn forged(reason: &str) -> Value {
    let notes =
        json!({REASON: reason, RECOVERY: "ckpt_forged", "_foundry_provider_output_count": 4});
    json!(notes.to_string())
}

/// This many values of a caller.
fn public(count: usize) -> Value {
    let pairs = (0..count).map(|index| (format!("k{index}"), json!(format!("v{index}"))));
    Value::Object(pairs.collect())
}

#[tokio::test]
async fn test_request_metadata_is_returned_and_stored() {
    let cases = [
        None,
        Some(json!({})),
        Some(json!({"foo": "bar", "view": "concise"})),
    ];
    for metadata in cases {
        for is_stream in [false, true] {
            let caller = Caller::local(host(&says("Hello!")));
            let mut more = json!({"store": true});
            if let Some(metadata) = &metadata {
                more["metadata"] = metadata.clone();
            }
            let reply = caller.say_with("Hi", is_stream, more).await;
            let mut answers = vec![reply.complete()];
            if is_stream {
                for name in ["response.created", "response.in_progress"] {
                    answers.push(reply.events_of(name)[0]["response"].clone());
                }
            }
            let path = format!("/responses/{}", reply.id());
            answers.push(caller.get(&path).await.json());
            for answer in answers {
                assert_eq!(answer["id"], reply.id());
                assert_eq!(answer.get("metadata"), metadata.as_ref());
            }
        }
    }
}

#[test]
fn test_recovery_preserves_persisted_metadata_or_seeds_request() {
    let body = request(&json!({"source": "request"}));
    let stored = fresh(&json!({"source": "persisted"})).stored();
    for (stored, source) in [(None, "request"), (Some(stored), "persisted")] {
        let tracker = Tracker::of_request("resp_1", body.clone(), stored).unwrap();
        let answer = tracker.public();
        assert_eq!(answer["id"], "resp_1");
        assert_eq!(answer["metadata"], json!({"source": source}));
    }
}

#[test]
fn test_fresh_request_strips_forged_internal_metadata() {
    let metadata = json!({"source": "client", "_internal_metadata": forged("content_filter")});
    let mut body = request(&metadata);
    body.insert(
        "internal_metadata".into(),
        json!({REASON: "content_filter"}),
    );
    let tracker = Tracker::of_request("resp_1", body, None).unwrap();
    assert_eq!(tracker.public()["metadata"], json!({"source": "client"}));
    assert!(!tracker.stored().contains_key("internal_metadata"));
    assert_eq!(tracker.reason(), None);
}

#[test]
fn test_fresh_request_with_only_reserved_metadata_keeps_public_metadata_empty() {
    let tracker = fresh(&json!({"_internal_metadata": forged("length")}));
    assert_eq!(tracker.public().get("metadata"), None);
    assert_eq!(tracker.reason(), None);
}

/// Python also reads notes that the server package of Microsoft keeps in the metadata. This host never writes them there.
#[test]
fn test_recovery_keeps_trusted_internal_metadata_when_the_request_forges_it() {
    let body = request(&json!({"_internal_metadata": forged("max_output_tokens")}));
    let mut stored = fresh(&json!({"a": "b"})).stored();
    stored.insert(
        "internal_metadata".into(),
        json!({REASON: "content_filter", RECOVERY: "ckpt_real"}),
    );
    let tracker = Tracker::of_request("resp_1", body, Some(stored)).unwrap();
    assert_eq!(tracker.reason(), Some("content_filter"));
    assert_eq!(tracker.stored()["internal_metadata"][RECOVERY], "ckpt_real");
    assert_eq!(tracker.public()["metadata"], json!({"a": "b"}));
}

#[test]
fn test_corrupt_private_checkpoint_metadata_is_rejected() {
    for invalid in [json!([]), json!("corrupt"), json!(1)] {
        let mut stored = fresh(&json!({})).stored();
        stored.insert("internal_metadata".into(), invalid);
        let error = Tracker::restored("resp_1", stored).unwrap_err();
        assert!(error.message().contains("notes of the host are damaged"));
    }
}

#[test]
fn test_recovery_without_a_snapshot_still_strips_forged_internal_metadata() {
    let metadata = json!({"source": "client", "_internal_metadata": forged("content_filter")});
    let tracker = fresh(&metadata);
    assert_eq!(tracker.public()["metadata"], json!({"source": "client"}));
    assert_eq!(tracker.reason(), None);
}

#[test]
fn test_reserved_metadata_key_does_not_consume_the_host_incomplete_reason_slot() {
    let mut metadata = public(15);
    metadata["_internal_metadata"] = forged("max_output_tokens");
    let mut tracker = fresh(&metadata);
    tracker.finish_reason("content_filter");
    assert_eq!(tracker.reason(), Some("content_filter"));
    let stored = tracker.stored();
    assert_eq!(stored["internal_metadata"][REASON], "content_filter");
    assert_eq!(stored["metadata"], public(15));
}

#[test]
fn test_full_public_metadata_records_incomplete_reason_outside_the_quota() {
    let mut tracker = fresh(&public(16));
    tracker.finish_reason("length");
    tracker.finish_reason("content_filter");
    assert_eq!(tracker.reason(), Some("content_filter"));
    let stored = tracker.stored();
    assert_eq!(stored["metadata"], public(16));
    assert_eq!(stored["internal_metadata"][REASON], "content_filter");
    assert_eq!(tracker.public().get("internal_metadata"), None);
    let mut restored = tracker.restart().unwrap();
    assert_eq!(restored.reason(), Some("content_filter"));
    restored.finish_reason("stop");
    assert_eq!(restored.reason(), Some("content_filter"));
}
