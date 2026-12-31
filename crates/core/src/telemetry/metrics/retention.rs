//! What a durable agent measures when it makes the saved state of a conversation smaller. The names are the ones of Python and .NET.
//!
//! They tell what the program did to the state in memory. No one of them says that the scheduler saved it.

use super::{Metric, MetricKind};

/// The name of the meter in all three languages.
pub const METER: &str = "agent_framework.durabletask";

const fn new(
    kind: MetricKind,
    name: &'static str,
    unit: &'static str,
    description: &'static str,
) -> Metric {
    Metric {
        name,
        unit,
        description,
        kind,
        limits: &[],
        meter: Some(METER),
    }
}

/// How often the size was looked at.
pub const EVALUATIONS: Metric = new(
    MetricKind::Counter,
    "durable.retention.evaluations",
    "{evaluation}",
    "Local retention evaluations.",
);

/// The limit of the state.
pub const BUDGET: Metric = new(
    MetricKind::Histogram,
    "durable.retention.budget",
    "By",
    "Requested resolved whole-entity pressure budget.",
);

/// The size of the state before and after.
pub const STATE_SIZE: Metric = new(
    MetricKind::Histogram,
    "durable.retention.state.size",
    "By",
    "Serialized entity JSON at a retention boundary.",
);

/// The messages that went.
pub const REMOVED_MESSAGES: Metric = new(
    MetricKind::Counter,
    "durable.retention.removed_messages",
    "{message}",
    "Messages removed from staged state.",
);

/// The entries of the conversation that went.
pub const REMOVED_ENTRIES: Metric = new(
    MetricKind::Counter,
    "durable.retention.removed_entries",
    "{entry}",
    "Entries removed from staged state.",
);

/// The bytes that went.
pub const RECLAIMED_BYTES: Metric = new(
    MetricKind::Counter,
    "durable.retention.reclaimed_bytes",
    "By",
    "Nonnegative byte reduction in staged state.",
);

/// How often the state could not get small enough.
pub const CAPACITY_FAILURES: Metric = new(
    MetricKind::Counter,
    "durable.retention.capacity_failures",
    "{failure}",
    "Unreachable pressure targets.",
);

/// How the state was written and given to the scheduler.
pub const WRITE_ATTEMPTS: Metric = new(
    MetricKind::Counter,
    "durable.retention.write_attempts",
    "{attempt}",
    "State serialization or host set_state outcomes, not durable commit confirmation.",
);

/// The turns that looked at the size.
pub const OPERATIONS: Metric = new(
    MetricKind::Counter,
    "durable.retention.operations",
    "{operation}",
    "Run operations with retention observations and their host write status.",
);

/// All of them, in the order of .NET.
pub const ALL: [Metric; 9] = [
    EVALUATIONS,
    BUDGET,
    STATE_SIZE,
    REMOVED_MESSAGES,
    REMOVED_ENTRIES,
    RECLAIMED_BYTES,
    CAPACITY_FAILURES,
    WRITE_ATTEMPTS,
    OPERATIONS,
];
