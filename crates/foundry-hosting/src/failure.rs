//! A failure in the log, without a word of a person.

use agent_framework_core::telemetry::{Telemetry, error_name};
use agent_framework_core::types::Error;

/// Writes the kind of an error into the log. Its text can have a part of a conversation, so it needs the switch for private data.
pub fn log_failure(telemetry: &Telemetry, what: &str, error: &Error) {
    let error_type = error_name(error);
    if telemetry.is_sensitive() {
        // Safe in a log: `error` is here only when the program allows private data, and `what` is a text of the host.
        tracing::error!(error_type, %error, "{what}");
    } else {
        // Safe in a log: `what` is a text of the host.
        tracing::error!(error_type, "{what}");
    }
}
