//! Token counts of images, speech and live sessions.

use agent_framework_core::types::UsageDetails;
use serde_json::Value;

use crate::response::json::Fields as _;

/// Reads the counts. A service that counts seconds and not tokens gives none.
pub(super) fn read(usage: &Value) -> Option<UsageDetails> {
    let inputs = usage
        .field("input_tokens_details")
        .or_else(|| usage.field("input_token_details"))
        .unwrap_or(&Value::Null);
    let outputs = usage.field("output_token_details").unwrap_or(&Value::Null);
    let counts = [
        (UsageDetails::INPUT, usage.number("input_tokens")),
        (UsageDetails::OUTPUT, usage.number("output_tokens")),
        (UsageDetails::TOTAL, usage.number("total_tokens")),
        ("prompt/audio_tokens", inputs.number("audio_tokens")),
        ("prompt/image_tokens", inputs.number("image_tokens")),
        ("prompt/text_tokens", inputs.number("text_tokens")),
        (UsageDetails::CACHE_READ, inputs.number("cached_tokens")),
        ("completion/audio_tokens", outputs.number("audio_tokens")),
        ("completion/text_tokens", outputs.number("text_tokens")),
    ];
    let mut details = UsageDetails::new();
    let mut is_empty = true;
    for (name, count) in counts.into_iter().filter(|(_, count)| count.is_some()) {
        details.set(name, count);
        is_empty = false;
    }
    (!is_empty).then_some(details)
}
