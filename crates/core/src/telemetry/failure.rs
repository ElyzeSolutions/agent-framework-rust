//! An error on a span.

use agent_framework_types::Error;
use tracing::Span;

use super::Telemetry;
use super::names::ERROR_TYPE;

/// The short name of an error, for example `TimedOut`. It is the same in each version and holds no private data.
#[must_use]
pub fn error_name(error: &Error) -> String {
    // The kinds have no fields, so this is only their name.
    format!("{:?}", error.kind())
}

impl Telemetry {
    /// Marks a span as failed. The text goes into it only when the program allows private data.
    ///
    /// The span must have the empty fields `error.type`, `otel.status_code` and `otel.status_description`.
    pub fn fail(&self, span: &Span, name: &str, text: &str) {
        span.record(ERROR_TYPE, name);
        span.record("otel.status_code", "ERROR");
        if self.is_sensitive() {
            // Safe in a span: `text` is here only when the switch for private data is on.
            span.record("otel.status_description", text);
            // The layer for `OpenTelemetry` makes the event `exception` of it.
            span.in_scope(
                // Safe in a log: `text` is here only when the switch for private data is on.
                || tracing::error!(exception.type = name, exception.message = text, "exception"),
            );
        }
    }
}
