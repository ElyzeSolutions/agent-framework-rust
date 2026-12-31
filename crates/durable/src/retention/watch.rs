//! What an operation measures about the size of its state.
//!
//! The numbers tell what the program did to the state in memory. The scheduler saves the state later, and it gives no word about it, so
//! no number says that something was saved. There is no id and no text of a conversation in them.

use std::sync::Arc;

use agent_framework_core::telemetry::metrics::retention as names;
use agent_framework_core::telemetry::{Amount, Metric, MetricAttributes, Telemetry, TelemetrySink};

/// Why the size was looked at.
#[derive(Clone, Copy)]
pub(super) enum Mechanism {
    /// Compaction hid messages.
    Eager,
    /// There is a budget.
    Pressure,
}

/// What came out.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Finding {
    /// The state is small enough.
    BelowThreshold,
    /// Messages went.
    Staged,
    /// What compaction hid must stay for now.
    Protected,
    /// What must stay is too large.
    ProtectedFloor,
    /// Nothing that may go makes enough room.
    UnreachableTarget,
}

/// How far an operation came.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    /// The state could not get small enough.
    TooLarge,
    /// The new state cannot take the place of the old one.
    Refused,
    /// The scheduler gets the new state.
    Given,
}

/// The sizes of the state before and after.
pub(super) type Sizes = (u64, u64);

/// The messages and the entries that went.
#[derive(Clone, Copy, Default)]
pub(super) struct Gone {
    pub(super) messages: usize,
    pub(super) entries: usize,
}

/// The measurements of one operation. Nothing of it is shared with another operation.
pub(crate) struct Watch {
    sink: Option<Arc<dyn TelemetrySink>>,
    has_looked: bool,
    has_deleted: bool,
}

impl Watch {
    pub(crate) fn new(telemetry: &Telemetry) -> Self {
        let sink = telemetry.sink();
        let is_on = !telemetry.is_disabled() && sink.is_measuring();
        Self {
            sink: is_on.then_some(sink),
            has_looked: false,
            has_deleted: false,
        }
    }

    /// Somebody wants the numbers.
    pub(super) const fn is_on(&self) -> bool {
        self.sink.is_some()
    }

    pub(super) fn record(
        &mut self,
        mechanism: Mechanism,
        finding: Finding,
        sizes: Option<Sizes>,
        budget: Option<u64>,
        gone: Gone,
    ) {
        self.has_looked = true;
        self.has_deleted |= gone.messages > 0;
        let mechanism = match mechanism {
            Mechanism::Eager => "eager",
            Mechanism::Pressure => "pressure",
        };
        let outcome = match finding {
            Finding::BelowThreshold => "below_threshold",
            Finding::Staged => "staged",
            Finding::Protected => "protected",
            Finding::ProtectedFloor => "protected_floor",
            Finding::UnreachableTarget => "unreachable_target",
        };
        let attributes: MetricAttributes = vec![
            ("mechanism", mechanism.into()),
            ("outcome", outcome.into()),
            ("commit_status", "not_attempted".into()),
        ];
        self.measure(&names::EVALUATIONS, 1, &attributes);
        if let Some(budget) = budget {
            self.measure(&names::BUDGET, budget, &attributes);
        }
        if let Some((before, after)) = sizes {
            for (phase, size) in [("before", before), ("after", after)] {
                let mut attributes = attributes.clone();
                attributes.push(("phase", phase.into()));
                self.measure(&names::STATE_SIZE, size, &attributes);
            }
            if gone.messages > 0 {
                let saved = before.saturating_sub(after);
                self.measure(&names::RECLAIMED_BYTES, saved, &attributes);
            }
        }
        for (metric, count) in [
            (names::REMOVED_MESSAGES, gone.messages),
            (names::REMOVED_ENTRIES, gone.entries),
        ] {
            if count > 0 {
                let count = u64::try_from(count).unwrap_or(u64::MAX);
                self.measure(&metric, count, &attributes);
            }
        }
        if matches!(
            finding,
            Finding::ProtectedFloor | Finding::UnreachableTarget
        ) {
            self.measure(&names::CAPACITY_FAILURES, 1, &attributes);
        }
    }

    /// The operation is over. One that did not look at the size has nothing to tell.
    pub(crate) fn end(self, end: End) {
        if !self.has_looked {
            return;
        }
        let attributes = |outcome: &str, status: &str| -> MetricAttributes {
            vec![
                ("outcome", outcome.into()),
                ("commit_status", status.into()),
                ("deletion_staged", self.has_deleted.into()),
            ]
        };
        let write = |stage: &str, mut attributes: MetricAttributes| {
            attributes.push(("stage", stage.into()));
            self.measure(&names::WRITE_ATTEMPTS, 1, &attributes);
        };
        let operation = match end {
            End::TooLarge => attributes("failed", "not_attempted"),
            End::Refused => {
                write("serialization", attributes("failed", "not_attempted"));
                attributes("failed", "not_attempted")
            }
            End::Given => {
                write("serialization", attributes("returned", "not_attempted"));
                write("set_state", attributes("returned", "unknown"));
                attributes("returned", "unknown")
            }
        };
        self.measure(&names::OPERATIONS, 1, &operation);
    }

    fn measure(&self, metric: &Metric, number: u64, attributes: &MetricAttributes) {
        if let Some(sink) = &self.sink {
            sink.measure(metric, Amount::Count(number), attributes);
        }
    }
}
