//! Numbers of tokens on a span.

use agent_framework_core::telemetry::{Conventions, names};
use agent_framework_core::types::UsageDetails;
use tracing::Span;

const INPUT_AUDIO_TOKENS: &str = "gen_ai.usage.input_audio_tokens";
const INPUT_TEXT_TOKENS: &str = "gen_ai.usage.input_text_tokens";
const OUTPUT_AUDIO_TOKENS: &str = "gen_ai.usage.output_audio_tokens";
const OUTPUT_TEXT_TOKENS: &str = "gen_ai.usage.output_text_tokens";

/// The names of the counts for each attribute. The first one that is there wins; the later ones are old names of providers.
const COUNTS: [(&str, &[&str]); 9] = [
    (names::INPUT_TOKENS, &[UsageDetails::INPUT]),
    (names::OUTPUT_TOKENS, &[UsageDetails::OUTPUT]),
    (
        names::CACHE_CREATION_TOKENS,
        &[
            UsageDetails::CACHE_CREATION,
            "anthropic.cache_creation_input_tokens",
            "openai.cache_write_tokens",
            "prompt/cache_write_tokens",
        ],
    ),
    (
        names::CACHE_READ_TOKENS,
        &[
            UsageDetails::CACHE_READ,
            "anthropic.cache_read_input_tokens",
            "openai.cached_input_tokens",
            "prompt/cached_tokens",
        ],
    ),
    (
        names::REASONING_TOKENS,
        &[
            UsageDetails::REASONING,
            "openai.reasoning_tokens",
            "completion/reasoning_tokens",
            "reasoning_tokens",
        ],
    ),
    // Only a live session has these two kinds of tokens apart.
    (INPUT_AUDIO_TOKENS, &["prompt/audio_tokens"]),
    (INPUT_TEXT_TOKENS, &["prompt/text_tokens"]),
    (OUTPUT_AUDIO_TOKENS, &["completion/audio_tokens"]),
    (OUTPUT_TEXT_TOKENS, &["completion/text_tokens"]),
];

/// Writes the counts on the span. The baseline knows only the first two.
pub(crate) fn write(span: &Span, usage: &UsageDetails, conventions: Conventions) {
    let known = match conventions {
        Conventions::Latest => COUNTS.len(),
        Conventions::Baseline => 2,
    };
    for (attribute, counts) in COUNTS.iter().take(known) {
        if let Some(count) = counts.iter().find_map(|name| usage.get(name)) {
            span.record(*attribute, count);
        }
    }
}
