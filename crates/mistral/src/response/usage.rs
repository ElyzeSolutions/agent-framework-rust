//! What an answer cost.

use agent_framework_core::types::{JsonMap, UsageDetails};
use serde_json::{Value, json};

use super::text;

/// The counts of an answer or of the last event of a stream.
pub(super) fn details(answer: &Value) -> Option<UsageDetails> {
    let usage = answer.get("usage")?;
    let count = |name: &str| usage.get(name).and_then(Value::as_i64);
    let detail = |name: &str| usage.get("prompt_tokens_details")?.get(name)?.as_i64();
    let cached = detail("cached_tokens");
    let counts = [
        (UsageDetails::INPUT, count("prompt_tokens")),
        (UsageDetails::OUTPUT, count("completion_tokens")),
        (UsageDetails::TOTAL, count("total_tokens")),
        (
            "mistral.prompt_audio_seconds",
            count("prompt_audio_seconds"),
        ),
        ("prompt/cached_tokens", cached),
        (UsageDetails::CACHE_READ, cached),
        ("mistral.prompt_audio_tokens", detail("audio_tokens")),
    ];
    let counts = counts
        .into_iter()
        .filter_map(|(name, count)| Some((name, count?)));
    let counts: Vec<_> = counts.collect();
    (!counts.is_empty()).then(|| counts.into_iter().collect())
}

/// The tier that served the request.
pub(super) fn metadata(answer: &Value) -> Option<JsonMap> {
    let tier = text(answer.get("usage")?, "service_tier")?;
    Some(JsonMap::from_iter([
        ("mistral".to_owned(), json!({"service_tier": tier})),
        ("service_tier".to_owned(), tier.into()),
    ]))
}
