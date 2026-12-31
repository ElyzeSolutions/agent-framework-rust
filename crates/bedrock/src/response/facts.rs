//! How an answer ended, and what it cost.

use agent_framework_core::types::{FinishReason, UsageDetails};
use serde_json::Value;

/// A reason that this version does not know stays as it is.
pub(super) fn finish_reason(reason: Option<&Value>) -> Option<FinishReason> {
    let reason = reason?.as_str().filter(|reason| !reason.is_empty())?;
    Some(match reason.to_ascii_lowercase().as_str() {
        "end_turn" | "stop_sequence" => FinishReason::STOP,
        "max_tokens" | "length" | "model_context_window_exceeded" => FinishReason::LENGTH,
        "content_filtered" | "guardrail_intervened" => FinishReason::CONTENT_FILTER,
        "tool_use" => FinishReason::TOOL_CALLS,
        _ => reason.to_owned().into(),
    })
}

/// `None` when the service counted nothing that we know.
pub(super) fn usage(usage: Option<&Value>) -> Option<UsageDetails> {
    let count = |key: &str| usage?.get(key)?.as_i64();
    let (read, written) = (
        count("cacheReadInputTokens"),
        count("cacheWriteInputTokens"),
    );
    // `inputTokens` has only the tokens beside the cache. The framework counts all of them as input.
    let input = [count("inputTokens"), read, written];
    let input = input.into_iter().flatten().reduce(i64::saturating_add);
    let counts = [
        (UsageDetails::INPUT, input),
        (UsageDetails::OUTPUT, count("outputTokens")),
        (UsageDetails::TOTAL, count("totalTokens")),
        (UsageDetails::CACHE_READ, read),
        (UsageDetails::CACHE_CREATION, written),
    ];
    let known = counts.into_iter().filter(|(_, count)| count.is_some());
    let usage: UsageDetails = known.collect();
    (!usage.is_empty()).then_some(usage)
}
