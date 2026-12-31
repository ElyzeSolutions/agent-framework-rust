//! The settings of a request on a span.

use agent_framework_core::ChatOptions;
use agent_framework_core::telemetry::names;
use serde_json::{Value, json};
use tracing::Span;

/// Writes the settings that the conventions know. Any other option stays out: it can hold a secret.
///
/// The span must have the fields.
pub(crate) fn write(span: &Span, options: &ChatOptions) {
    let numbers = [
        (names::TEMPERATURE, options.temperature),
        (names::TOP_P, options.top_p),
        (names::FREQUENCY_PENALTY, options.frequency_penalty),
        (names::PRESENCE_PENALTY, options.presence_penalty),
    ];
    for (name, value) in numbers {
        if let Some(value) = value {
            // Safe in a span: `value` is a number.
            span.record(name, value);
        }
    }
    if let Some(seed) = options.seed {
        // Safe in a span: `seed` is a number.
        span.record(names::SEED, seed);
    }
    if let Some(limit) = options.max_tokens {
        // `OpenTelemetry` has only numbers with a sign. Another one becomes a text.
        span.record(names::MAX_TOKENS, i64::from(limit));
    }
    if let Some(top_k) = extra(options, "top_k").and_then(Value::as_i64) {
        // Safe in a span: `top_k` is a number.
        span.record(names::TOP_K, top_k);
    }
    if let Some(stop) = &options.stop {
        // Safe in a span: `json` is a setting of the program.
        span.record(names::STOP_SEQUENCES, json!(stop).to_string());
    }
}

/// An option that only some services have.
fn extra<'a>(options: &'a ChatOptions, name: &str) -> Option<&'a Value> {
    let extra = options.extra.get(name);
    extra.or_else(|| options.additional_properties.get(name))
}
