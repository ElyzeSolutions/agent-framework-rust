//! Token counts of an answer.

use agent_framework_core::types::UsageDetails;
use serde_json::Value;

use crate::response::json::Fields;

/// The object of the service, the name of the count there, and the names of the framework.
type Count = (&'static str, &'static str, &'static [&'static str]);

const COUNTS: [Count; 7] = [
    (
        "completion_tokens_details",
        "accepted_prediction_tokens",
        &["completion/accepted_prediction_tokens"],
    ),
    (
        "completion_tokens_details",
        "audio_tokens",
        &["completion/audio_tokens"],
    ),
    (
        "completion_tokens_details",
        "reasoning_tokens",
        &["completion/reasoning_tokens", UsageDetails::REASONING],
    ),
    (
        "completion_tokens_details",
        "rejected_prediction_tokens",
        &["completion/rejected_prediction_tokens"],
    ),
    (
        "prompt_tokens_details",
        "audio_tokens",
        &["prompt/audio_tokens"],
    ),
    (
        "prompt_tokens_details",
        "cache_write_tokens",
        &["prompt/cache_write_tokens", UsageDetails::CACHE_CREATION],
    ),
    (
        "prompt_tokens_details",
        "cached_tokens",
        &["prompt/cached_tokens", UsageDetails::CACHE_READ],
    ),
];

/// Reads the counts. A count that the service did not send stays absent, and a 0 stays a 0.
pub(super) fn read(usage: &Value) -> Option<UsageDetails> {
    let mut details = UsageDetails::new();
    let mut set = |names: &[&'static str], count: Option<i64>| {
        for name in names.iter().filter(|_| count.is_some()) {
            details.set(*name, count);
        }
    };
    set(&[UsageDetails::INPUT], usage.number("prompt_tokens"));
    set(&[UsageDetails::OUTPUT], usage.number("completion_tokens"));
    set(&[UsageDetails::TOTAL], usage.number("total_tokens"));
    for (part, count, names) in COUNTS {
        set(names, usage.field(part).and_then(|part| part.number(count)));
    }
    (!details.is_empty()).then_some(details)
}
