//! Lines of the log with private data.

/// Writes a line with the level `trace` only when the program lets its telemetry tell private data.
///
/// The level alone is not enough: a person who looks for a mistake switches it on for all crates, and does not think of the words of others.
macro_rules! trace_private {
    ($($line:tt)+) => {
        if agent_framework_core::telemetry::Telemetry::process().is_sensitive() {
            // Safe in a log: `line` is written only when the switch for private data is on.
            tracing::trace!($($line)+);
        }
    };
}
pub(crate) use trace_private;
