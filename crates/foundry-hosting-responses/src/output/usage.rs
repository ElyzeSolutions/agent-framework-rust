//! Counts the tokens of an answer.

use std::collections::BTreeMap;

use agent_framework_core::types::{MergeMode, UsageDetails};
use serde_json::{Value, json};

const KNOWN: [&str; 6] = [
    UsageDetails::INPUT,
    UsageDetails::OUTPUT,
    UsageDetails::TOTAL,
    UsageDetails::CACHE_READ,
    UsageDetails::CACHE_CREATION,
    UsageDetails::REASONING,
];

/// True when the counts have a number that the protocol knows.
pub(crate) fn has_counts(usage: &UsageDetails) -> bool {
    KNOWN.iter().any(|name| usage.get(name).is_some())
}

/// The counts of an answer. Each source, for example an executor of a workflow, counts by itself, because a new total of one source must
/// not remove the counts of another one.
#[derive(Debug, Default)]
pub(crate) struct Usage {
    closed: Option<UsageDetails>,
    sources: BTreeMap<Option<String>, UsageDetails>,
}

impl Usage {
    /// Goes on with saved counts.
    pub(crate) fn restored(saved: Option<UsageDetails>) -> Self {
        Self {
            closed: saved,
            ..Self::default()
        }
    }

    pub(crate) fn add(
        &mut self,
        usage: &UsageDetails,
        mode: Option<MergeMode>,
        source: Option<&str>,
    ) {
        if !has_counts(usage) {
            return;
        }
        let total = self.sources.entry(source.map(str::to_owned)).or_default();
        if mode == Some(MergeMode::Replace) {
            *total = UsageDetails::new();
        }
        *total += usage;
    }

    /// The source starts a new count. The counts until now stay.
    pub(crate) fn close_source(&mut self, source: Option<&str>) {
        if let Some(usage) = self.sources.remove(&source.map(str::to_owned)) {
            *self.closed.get_or_insert_default() += &usage;
        }
    }

    pub(crate) fn total(&self) -> Option<UsageDetails> {
        let mut total = self.closed.clone();
        for usage in self.sources.values() {
            *total.get_or_insert_default() += usage;
        }
        total
    }

    /// The counts in the form of the protocol.
    pub(crate) fn to_json(&self) -> Option<Value> {
        let total = self.total()?;
        let count = |name| total.get(name).unwrap_or(0);
        let (input, output) = (count(UsageDetails::INPUT), count(UsageDetails::OUTPUT));
        let all = total.get(UsageDetails::TOTAL);
        Some(json!({
            "input_tokens": input,
            "input_tokens_details": {
                "cached_tokens": count(UsageDetails::CACHE_READ),
                "cache_write_tokens": count(UsageDetails::CACHE_CREATION),
            },
            "output_tokens": output,
            "output_tokens_details": {"reasoning_tokens": count(UsageDetails::REASONING)},
            "total_tokens": all.unwrap_or_else(|| input.saturating_add(output)),
        }))
    }
}
