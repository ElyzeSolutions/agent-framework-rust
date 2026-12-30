//! The tokens of a run are the sum of all its model calls.

use agent_framework_core::Tool;
use agent_framework_core::types::{ChatResponse, Content, ContentKind, MergeMode, UsageDetails};
use agent_framework_testkit::{FakeClient, Play, Reply, answer, options, say, tool, update};

use super::empty_call;

fn get_value() -> Tool {
    tool("get_value", &[], |_| "value".to_owned())
}

fn tokens(input: i64, output: i64) -> UsageDetails {
    UsageDetails::new()
        .with("input_token_count", input)
        .with("output_token_count", output)
}

fn counts(usage: &UsageDetails) -> (Option<i64>, Option<i64>) {
    (
        usage.get("input_token_count"),
        usage.get("output_token_count"),
    )
}

fn total(response: &ChatResponse) -> (Option<i64>, Option<i64>) {
    counts(response.usage_details.as_ref().unwrap())
}

/// The counts of the model call so far. Each one takes the place of the one before it.
fn count_update(usage: UsageDetails) -> agent_framework_core::types::ChatResponseUpdate {
    update(vec![
        Content::usage(usage).with_merge_mode(MergeMode::Replace),
    ])
}

#[tokio::test]
async fn test_streaming_function_loop_sums_usage_across_provider_turns() {
    let client = FakeClient::new([
        vec![
            update(vec![empty_call("call_1", "get_value")]),
            count_update(tokens(3, 2)),
        ],
        vec![
            update(vec![Content::text("done")]),
            count_update(tokens(5, 4)),
        ],
    ]);
    let played = Play::new(&client, options(&[get_value()])).stream().await;
    assert_eq!(total(played.response()), (Some(8), Some(6)));
}

#[tokio::test]
async fn test_function_loop_sums_usage_across_provider_turns() {
    let mut first = answer(vec![empty_call("call_1", "get_value")]);
    first.usage_details = Some(tokens(3, 2));
    let mut last = say("done");
    last.usage_details = Some(tokens(5, 4));
    let client = FakeClient::new([first, last]);
    let response = Play::new(&client, options(&[get_value()]))
        .whole()
        .await
        .unwrap()
        .response;
    assert_eq!(total(&response), (Some(8), Some(6)));
}

#[tokio::test]
async fn test_streaming_function_loop_emits_a_usage_correction_for_usage_only_the_final_response_reports()
 {
    let mut last = say("done");
    last.usage_details = Some(tokens(5, 4));
    let first = vec![
        update(vec![empty_call("call_1", "get_value")]),
        count_update(tokens(3, 2)),
    ];
    let last = Reply::Both(vec![update(vec![Content::text("done")])], last);
    let client = FakeClient::new([first]).then(last);
    let played = Play::new(&client, options(&[get_value()])).stream().await;
    let shown = played.contents().filter_map(|content| match &content.kind {
        ContentKind::Usage(usage) => Some(counts(&usage.usage_details)),
        _ => None,
    });
    assert_eq!(shown.last(), Some((Some(8), Some(6))));
    assert_eq!(total(played.response()), (Some(8), Some(6)));
}
