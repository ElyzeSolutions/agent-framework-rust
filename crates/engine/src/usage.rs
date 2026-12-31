//! The tokens of all model calls of a run.

use std::collections::BTreeSet;

use agent_framework_core::types::{ChatResponse, Content, ContentKind, MergeMode, UsageDetails};

/// Adds the tokens of the model calls, and shows them to the reader of the stream.
///
/// Each call of the model counts from 0 again. So from the second call on, the reader gets the total so far, and it takes the place of
/// the total before it.
#[derive(Debug, Default)]
pub(crate) struct Usage {
    done: Counts,
    /// What the current call has sent so far.
    current: Counts,
    /// The last total that the reader got in this call.
    shown: Option<UsageDetails>,
}

/// A sum that knows which of its counts are not complete.
#[derive(Debug, Default, Clone)]
struct Counts {
    sum: Option<UsageDetails>,
    unmeasured: BTreeSet<String>,
}

impl Counts {
    fn add(&mut self, later: &UsageDetails) {
        let sum = self.sum.get_or_insert_default();
        sum.add_tracked(later, &mut self.unmeasured);
    }

    /// The sum. A count that is not complete has no value: a part must not look like the whole.
    fn measured(&self) -> Option<UsageDetails> {
        let mut sum = self.sum.clone()?;
        for name in &self.unmeasured {
            sum.set(name.clone(), None);
        }
        Some(sum)
    }
}

impl Usage {
    /// Changes the usage in an update to the total of the run so far. The first model call of a run passes unchanged.
    pub(crate) fn show(&mut self, contents: &mut [Content]) {
        for content in contents {
            let ContentKind::Usage(usage) = &mut content.kind else {
                continue;
            };
            if content.merge_mode == Some(MergeMode::Replace) {
                self.current = Counts::default();
            }
            self.current.add(&usage.usage_details);
            if self.done.sum.is_none() {
                continue;
            }
            let mut total = self.done.clone();
            if let Some(current) = self.current.measured() {
                total.add(&current);
            }
            if let Some(total) = total.measured() {
                self.shown = Some(total.clone());
                usage.usage_details = total;
                content.merge_mode = Some(MergeMode::Replace);
            }
        }
    }

    /// Ends one model call. The answer is a correction for the reader, when the last total that it got is not right.
    pub(crate) fn finish_call(&mut self, response: &ChatResponse) -> Option<Content> {
        let last = Counts {
            sum: response.usage_details.clone(),
            unmeasured: response.unmeasured_usage_counts.clone(),
        };
        let used = last.measured().or_else(|| self.current.measured());
        self.current = Counts::default();
        let shown = self.shown.take();
        let had_more = self.done.sum.is_some();
        self.done.add(&used?);
        let total = self.done.measured().filter(|_| had_more)?;
        (shown.as_ref() != Some(&total)).then(|| snapshot(total))
    }

    /// The total as a part of an update.
    pub(crate) fn total(&self) -> Option<Content> {
        self.done.measured().map(snapshot)
    }

    /// The sum of all calls.
    pub(crate) fn sum(&self) -> Option<&UsageDetails> {
        self.done.sum.as_ref()
    }

    /// Writes the sum into the answer of the run.
    pub(crate) fn write(&self, response: &mut ChatResponse) {
        response.usage_details.clone_from(&self.done.sum);
        response
            .unmeasured_usage_counts
            .clone_from(&self.done.unmeasured);
    }
}

fn snapshot(total: UsageDetails) -> Content {
    Content::usage(total).with_merge_mode(MergeMode::Replace)
}
