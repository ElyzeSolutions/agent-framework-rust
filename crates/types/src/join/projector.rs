//! The usage of several streams that a caller sees as one.

use crate::UsageDetails;
use crate::content::{Content, ContentKind, MergeMode};

/// Shows the usage of several inner streams, one after the other, as the usage of one outer stream.
///
/// Each inner stream begins to count at 0 again, and its snapshots would remove the usage of the streams before it. So from the
/// second stream on, each usage becomes a snapshot of the total. The first stream does not change.
///
/// Call [`project`](Self::project) for each update, and [`complete_inner_stream`](Self::complete_inner_stream) after each stream.
#[derive(Debug, Clone, Default)]
pub struct CumulativeUsageProjector {
    completed: Option<UsageDetails>,
    /// The last snapshot of the current stream, and what came after it.
    snapshot: Option<UsageDetails>,
    added: Option<UsageDetails>,
}

impl CumulativeUsageProjector {
    /// A projector before the first stream.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Changes the usage in the contents of one update to the total of all streams so far.
    pub fn project(&mut self, contents: &mut [Content]) {
        for content in contents {
            let ContentKind::Usage(usage) = &mut content.kind else {
                continue;
            };
            let replaces = content.merge_mode == Some(MergeMode::Replace);
            if replaces {
                self.snapshot = Some(usage.usage_details.clone());
                self.added = None;
            } else {
                add(&mut self.added, &usage.usage_details);
            }
            let Some(completed) = &self.completed else {
                continue;
            };
            let mut total = completed.clone();
            if replaces {
                total.add_measured(&usage.usage_details);
            } else if let Some(current) = self.current() {
                total.add_measured(&current);
            }
            usage.usage_details = total;
            content.merge_mode = Some(MergeMode::Replace);
        }
    }

    /// Says that the current inner stream has ended.
    pub fn complete_inner_stream(&mut self) {
        if let Some(current) = self.current() {
            add(&mut self.completed, &current);
        }
        self.snapshot = None;
        self.added = None;
    }

    /// The usage of the current inner stream.
    fn current(&self) -> Option<UsageDetails> {
        let Some(snapshot) = &self.snapshot else {
            return self.added.clone();
        };
        let mut current = snapshot.clone();
        // Without an addition, this still takes away the values that are not counts.
        current.add_measured(self.added.as_ref().unwrap_or(&UsageDetails::new()));
        Some(current)
    }
}

/// Adds to a total that begins without counts. A value that is not a count is not in the total.
fn add(total: &mut Option<UsageDetails>, later: &UsageDetails) {
    total.get_or_insert_default().add_measured(later);
}
