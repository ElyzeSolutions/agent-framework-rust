//! Token counts.

use std::borrow::Cow;
use std::collections::BTreeMap;

use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::JsonMap;

/// Token counts by name. A provider can add names of its own.
///
/// A count can be there without a value: the provider named it and did not measure it. That is not the same as 0.
///
/// JSON can hold a value that is not a count, for example a text. It is written again as it came, but no method shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UsageDetails {
    counts: BTreeMap<Cow<'static, str>, Option<i64>>,
    other: BTreeMap<String, Value>,
}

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
        let name = name.into();
        self.other.remove(name.as_ref());
        self.counts.insert(name, count.into());
    }

    /// The count with this name, when the provider measured it.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<i64> {
        self.counts.get(name).copied().flatten()
    }

    /// True when the provider named this count, measured or not.
    #[must_use]
    pub fn contains(&self, name: &str) -> bool {
        self.counts.contains_key(name)
    }

    /// All names with their counts.
    pub fn iter(&self) -> impl Iterator<Item = (&str, Option<i64>)> {
        self.counts
            .iter()
            .map(|(name, count)| (name.as_ref(), *count))
    }

    /// True without any name.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.counts.is_empty() && self.other.is_empty()
    }

    /// Adds later counts by name with `sum`. A name that only one side has counts as 0 on the other side.
    pub(crate) fn combine(
        &mut self,
        later: &Self,
        sum: impl Fn(Option<i64>, Option<i64>) -> Option<i64>,
    ) {
        for (name, count) in &mut self.counts {
            let second = later.counts.get(name).copied().unwrap_or(Some(0));
            *count = sum(*count, second);
        }
        for (name, count) in &later.counts {
            if !self.counts.contains_key(name) {
                self.counts.insert(name.clone(), sum(Some(0), *count));
            }
        }
        for name in std::mem::take(&mut self.other)
            .keys()
            .chain(later.other.keys())
        {
            tracing::warn!(
                name,
                "a usage value is not a count and is left out of the sum"
            );
            self.counts.remove(name.as_str());
        }
    }
}

impl Serialize for UsageDetails {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.counts.len() + self.other.len()))?;
        for (name, count) in &self.counts {
            map.serialize_entry(name, count)?;
        }
        for (name, value) in &self.other {
            map.serialize_entry(name, value)?;
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for UsageDetails {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut usage = Self::new();
        for (name, value) in JsonMap::deserialize(deserializer)? {
            match value.as_i64() {
                None if !value.is_null() => {
                    usage.other.insert(name, value);
                }
                count => usage.set(name, count),
            }
        }
        Ok(usage)
    }
}

impl<N: Into<Cow<'static, str>>, C: Into<Option<i64>>> FromIterator<(N, C)> for UsageDetails {
    fn from_iter<I: IntoIterator<Item = (N, C)>>(counts: I) -> Self {
        let counts = counts.into_iter();
        Self {
            counts: counts
                .map(|(name, count)| (name.into(), count.into()))
                .collect(),
            other: BTreeMap::new(),
        }
    }
}
