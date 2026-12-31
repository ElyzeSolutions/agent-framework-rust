//! The results of a search.

use std::fmt;
use std::pin::Pin;
use std::task::{Context, Poll};

use agent_framework_types::{JsonMap, Result};
use futures_core::Stream;
use futures_util::{StreamExt, TryStreamExt};
use serde::Serialize;

/// One match.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct SearchResult<T> {
    /// The record.
    pub record: T,
    /// How good it is, in the meaning of the metric. Not every search has a score.
    pub score: Option<f64>,
}

impl<T> SearchResult<T> {
    /// A match with its score.
    pub fn new(record: T, score: impl Into<Option<f64>>) -> Self {
        Self {
            record,
            score: score.into(),
        }
    }
}

/// The results of a search, the best one first. They can come one by one while the caller reads.
#[must_use = "the results come only when somebody reads them"]
pub struct SearchResults<T> {
    /// More about the search, for example a total count. The names start with the name of the store.
    pub metadata: JsonMap,
    items: Pin<Box<dyn Stream<Item = Result<SearchResult<T>>> + Send>>,
}

impl<T: Send + 'static> SearchResults<T> {
    /// Results that come one by one.
    pub fn from_stream(
        items: impl Stream<Item = Result<SearchResult<T>>> + Send + 'static,
    ) -> Self {
        Self {
            metadata: JsonMap::new(),
            items: Box::pin(items),
        }
    }

    /// Results that are there already.
    pub fn new(items: Vec<SearchResult<T>>) -> Self {
        Self::from_stream(futures_util::stream::iter(items.into_iter().map(Ok)))
    }

    /// Sets the metadata.
    pub fn with_metadata(mut self, metadata: JsonMap) -> Self {
        self.metadata = metadata;
        self
    }

    /// Reads all results.
    ///
    /// # Errors
    ///
    /// The store failed while the results came.
    pub async fn collect(self) -> Result<Vec<SearchResult<T>>> {
        self.items.try_collect().await
    }

    /// Changes each result. The metadata stays.
    pub(crate) fn map_results<U: Send + 'static>(
        self,
        change: impl FnMut(Result<SearchResult<T>>) -> Result<SearchResult<U>> + Send + 'static,
    ) -> SearchResults<U> {
        SearchResults::from_stream(self.items.map(change)).with_metadata(self.metadata)
    }
}

impl<T> Stream for SearchResults<T> {
    type Item = Result<SearchResult<T>>;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.items.as_mut().poll_next(context)
    }
}

impl<T> fmt::Debug for SearchResults<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SearchResults")
            .field("metadata", &self.metadata)
            .finish_non_exhaustive()
    }
}
