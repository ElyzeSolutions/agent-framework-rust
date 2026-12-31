use agent_framework_compaction::{CallPair, ContentPlace, call_result_pairs, new_requests};
use agent_framework_core::types::{Content, FunctionCall, Message};
use serde_json::json;

use crate::support::{REJECTED_KEY, model};

fn place(message: usize, content: usize) -> ContentPlace {
    ContentPlace { message, content }
}

fn pair(content: usize) -> CallPair {
    CallPair {
        call: place(0, content),
        result: place(1, content),
    }
}

/// A call with an id of its own. All calls share one call id.
fn occurrence(id: &str) -> Content {
    let call = FunctionCall::new(
        "shared",
        "compact_context",
        json!({"reason": id}).to_string(),
    );
    Content::from(FunctionCall {
        id: Some(id.to_owned()),
        ..call
    })
}

fn result_of(id: &str, text: &str) -> Content {
    let mut result = Content::function_result("shared", text);
    result.as_function_result_mut().unwrap().id = Some(id.to_owned());
    result
}

#[test]
fn test_completed_function_calls_correlates_reused_call_id_by_occurrence() {
    let calls = ["occ-rejected", "occ-approved", "occ-unresolved"].map(occurrence);
    let refusal = result_of(
        "occ-rejected",
        "Error: Tool call invocation was rejected by user.",
    );
    let messages = [
        model(calls.to_vec()),
        Message::tool(vec![
            refusal.with_property(REJECTED_KEY, true),
            result_of("occ-approved", "Compaction requested."),
        ]),
    ];
    let completed = new_requests(&messages.each_ref(), "compact_context");
    assert_eq!(completed, [pair(1)]);
}

#[test]
fn test_completed_function_calls_uses_fifo_for_idless_reused_call_id() {
    let call = || Content::function_call("shared", "compact_context", "{}");
    let messages = [
        model(vec![call(), call()]),
        Message::tool(vec![Content::function_result(
            "shared",
            "Compaction requested.",
        )]),
    ];
    let completed = new_requests(&messages.each_ref(), "compact_context");
    assert_eq!(completed, [pair(0)]);
}

#[test]
fn test_function_call_result_pairs_scales_linearly_for_idless_reused_call_id() {
    let calls = (0..500).map(|index| {
        let arguments = json!({"index": index}).to_string();
        Content::function_call("shared", "compact_context", arguments)
    });
    let results =
        (0..500).map(|index| Content::function_result("shared", format!("result-{index}")));
    let messages = [model(calls.collect()), Message::tool(results.collect())];

    let pairs = call_result_pairs(&messages.each_ref());

    assert_eq!(pairs, (0..500).map(pair).collect::<Vec<_>>());
}
