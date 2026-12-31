//! The tokens of an answer.

use agent_framework_core::types::{
    AgentResponse, Content, ContinuationToken, MergeMode, Message, UsageDetails,
};
use agent_framework_foundry_hosting_responses::testkit::Tracker;
use agent_framework_testkit::{Act, Logs, agent_update};
use serde_json::{Value, json};

use super::{deltas, read, with_mode};
use crate::support::{Caller, Reply, agent, both, host, map, stream, text};

fn usage(counts: Value) -> Content {
    let counts: UsageDetails = serde_json::from_value(counts).unwrap();
    Content::usage(counts)
}

fn counts(input: i64, output: i64) -> Value {
    json!({"input_token_count": input, "output_token_count": output})
}

fn last(counts: Option<Value>) -> AgentResponse {
    AgentResponse {
        usage_details: counts.map(|counts| serde_json::from_value(counts).unwrap()),
        ..AgentResponse::new(vec![Message::assistant("hello")])
    }
}

/// The input and the output of an answer.
fn tokens(reply: &Reply) -> Option<(i64, i64)> {
    let usage = reply.answer()["usage"].clone();
    let count = |name: &str| usage[name].as_i64();
    count("input_tokens").zip(count("output_tokens"))
}

async fn say(act: Act, is_stream: bool) -> Reply {
    Caller::local(host(&agent(act)))
        .say("Hello", is_stream)
        .await
}

#[tokio::test]
async fn test_usage_is_aggregated_in_completed_response() {
    let logs = Logs::start();
    let all = |input: i64, output: i64, read: i64, write: i64, think: i64| {
        vec![usage(json!({
            "input_token_count": input, "output_token_count": output, "total_token_count": input + output,
            "cache_read_input_token_count": read, "cache_creation_input_token_count": write,
            "reasoning_output_token_count": think,
        }))]
    };
    let reply = read(stream(vec![
        vec![text("Hello ")],
        all(10, 2, 3, 4, 1),
        vec![text("world!")],
        all(5, 4, 2, 1, 2),
    ]))
    .await;
    assert_eq!(reply.events_of("response.output_item.added").len(), 1);
    assert_eq!(deltas(&reply, "output_text").len(), 2);
    let expected = json!({
        "input_tokens": 15, "input_tokens_details": {"cached_tokens": 5, "cache_write_tokens": 5},
        "output_tokens": 6, "output_tokens_details": {"reasoning_tokens": 3}, "total_tokens": 21,
    });
    assert_eq!(reply.complete()["usage"], expected);
    assert_eq!(logs.warnings(), [] as [String; 0]);
}

#[tokio::test]
async fn test_usage_honors_merge_mode() {
    use MergeMode::{Append, Replace};
    let cases = [
        ([Replace, Replace], (250, 25)),
        ([Append, Append], (350, 35)),
        ([Append, Replace], (250, 25)),
    ];
    for (modes, expected) in cases {
        let turns = [100, 250].into_iter().zip(modes);
        let mut updates = vec![vec![text("Hello")]];
        updates.extend(
            turns.map(|(input, mode)| vec![with_mode(usage(counts(input, input / 10)), mode)]),
        );
        let reply = read(stream(updates)).await;
        assert_eq!(tokens(&reply), Some(expected));
        let total = reply.answer()["usage"]["total_tokens"].as_i64();
        assert_eq!(total, Some(expected.0 + expected.1));
    }
}

#[tokio::test]
async fn test_regular_agent_uses_final_usage_only_as_fallback() {
    let end = || Some(counts(8, 3));
    let none = || json!({"input_token_count": null});
    let cases = [
        (None, end(), Some((8, 3))),
        (Some(json!({})), end(), Some((8, 3))),
        (Some(none()), end(), Some((8, 3))),
        (
            Some(json!({"input_token_count": true})),
            end(),
            Some((8, 3)),
        ),
        (Some(json!({"provider_call_count": 1})), end(), Some((8, 3))),
        (Some(counts(0, 0)), end(), Some((0, 0))),
        (Some(counts(4, 1)), end(), Some((4, 1))),
        (Some(json!({})), None, None),
        (Some(none()), None, None),
        (Some(json!({"provider_call_count": 1})), None, None),
        (None, Some(json!({})), None),
        (None, None, None),
    ];
    for (streamed, end, expected) in cases {
        for is_stream in [false, true] {
            let mut contents = vec![text("hello")];
            contents.extend(streamed.clone().map(usage));
            let updates = vec![agent_update(None, contents)];
            let reply = say(both(updates, last(end.clone())), is_stream).await;
            assert_eq!(reply.text(), "hello");
            assert_eq!(tokens(&reply), expected, "{streamed:?} {end:?}");
        }
    }
}

#[tokio::test]
async fn test_empty_usage_snapshot_does_not_replace_usable_streamed_usage() {
    for empty in [json!({}), json!({"input_token_count": null})] {
        for is_stream in [false, true] {
            let updates = vec![
                agent_update(None, vec![usage(counts(4, 1))]),
                agent_update(
                    None,
                    vec![with_mode(usage(empty.clone()), MergeMode::Replace)],
                ),
            ];
            let reply = say(both(updates, last(Some(counts(8, 3)))), is_stream).await;
            reply.complete();
            assert_eq!(tokens(&reply), Some((4, 1)));
        }
    }
}

#[tokio::test]
async fn test_unfinished_agent_response_keeps_final_usage() {
    for is_stream in [false, true] {
        let mut last = last(Some(counts(8, 3)));
        let token = json!({"response_id": "private-provider-token"});
        last.continuation_token = Some(ContinuationToken(map(token)));
        let reply = say(both(vec![], last), is_stream).await;
        reply.assert_broken();
        assert_eq!(tokens(&reply), Some((8, 3)));
        assert!(!reply.body.contains("private-provider-token"));
    }
}

/// A run after a restart counts for itself. The counts before the restart stay.
#[test]
fn test_restored_usage_does_not_suppress_current_run_fallback() {
    let details = |value: Value| -> UsageDetails { serde_json::from_value(value).unwrap() };
    for (run, expected) in [
        (counts(8, 3), (15, 4)),
        (counts(4, 1), (11, 2)),
        (counts(0, 0), (7, 1)),
    ] {
        let mut lost = Tracker::new("resp_1");
        lost.save_usage(&details(counts(7, 1)));
        let mut tracker = lost.restart().unwrap();
        let run = with_mode(usage(run), MergeMode::Replace);
        tracker.add(&run, None, None).unwrap();
        let usage = tracker.usage().unwrap();
        let count = |name: &str| usage[name].as_i64().unwrap();
        assert_eq!((count("input_tokens"), count("output_tokens")), expected);
    }
}
