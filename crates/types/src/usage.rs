//! Token counts.

use std::borrow::Cow;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Token counts by name. A provider can add names of its own.
///
/// A count can be there without a value: the provider named it and did not measure it. That is not the same as 0.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct UsageDetails(BTreeMap<Cow<'static, str>, Option<i64>>);

impl UsageDetails {
    /// Tokens that went to the model, with the ones from the cache.
    pub const INPUT: &'static str = "input_token_count";
    /// Tokens that the model wrote, with its reasoning.
    pub const OUTPUT: &'static str = "output_token_count";
    /// Input and output together.
    pub const TOTAL: &'static str = "total_token_count";
    /// Input tokens that were written into the cache.
    pub const CACHE_CREATION: &'static str = "cache_creation_input_token_count";
    /// Input tokens that came from the cache.
    pub const CACHE_READ: &'static str = "cache_read_input_token_count";
    /// Output tokens that the model used to think.
    pub const REASONING: &'static str = "reasoning_output_token_count";

    /// No counts.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets a count.
    #[must_use]
    pub fn with(
        mut self,
        name: impl Into<Cow<'static, str>>,
        count: impl Into<Option<i64>>,
    ) -> Self {
        self.set(name, count);
        self
    }

    /// Sets a count.
    pub fn set(&mut self, name: impl Into<Cow<'static, str>>, count: impl Into<Option<i64>>) {
        self.0.insert(name.into(), count.into());
    }

    /// The count with this name, when the provider measured it.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<i64> {
        self.0.get(name).copied().flatten()
    }

    /// True when the provider named this count, measured or not.
    #[must_use]
    pub fn contains(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    /// All names with their counts.
    pub fn iter(&self) -> impl Iterator<Item = (&str, Option<i64>)> {
        self.0.iter().map(|(name, count)| (name.as_ref(), *count))
    }

    /// True without any name.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl<N: Into<Cow<'static, str>>, C: Into<Option<i64>>> FromIterator<(N, C)> for UsageDetails {
    fn from_iter<I: IntoIterator<Item = (N, C)>>(counts: I) -> Self {
        Self(
            counts
                .into_iter()
                .map(|(name, count)| (name.into(), count.into()))
                .collect(),
        )
    }
}
