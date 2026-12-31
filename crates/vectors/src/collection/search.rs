//! Search.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_types::{Error, ErrorKind, Result};

use super::codec::{decode, fit};
use super::embed::{check_answer, options_for};
use super::{Collection, Record, Search, check_top, wrap};
use crate::Vector;
use crate::definition::{Definition, Field, VectorField};
use crate::filter::to_condition;
use crate::store::{RawSearch, SearchMode, SearchResult, SearchResults};

/// Something that a search tool can search: a [`Collection`], or an own type.
pub trait VectorSearch<T>: Send + Sync {
    /// Searches, the best result first.
    fn search(&self, search: Search) -> BoxFuture<'_, Result<SearchResults<T>>>;

    /// The fields, when they are known. A tool checks its filter against them.
    fn definition(&self) -> Option<&Definition> {
        None
    }
}

impl<T: Record> VectorSearch<T> for Collection<T> {
    fn search(&self, search: Search) -> BoxFuture<'_, Result<SearchResults<T>>> {
        Box::pin(Collection::search(self, search))
    }

    fn definition(&self) -> Option<&Definition> {
        Some(Collection::definition(self))
    }
}

#[deny(clippy::missing_trait_methods)]
impl<T, S: VectorSearch<T> + ?Sized> VectorSearch<T> for Arc<S> {
    fn search(&self, search: Search) -> BoxFuture<'_, Result<SearchResults<T>>> {
        (**self).search(search)
    }

    fn definition(&self) -> Option<&Definition> {
        (**self).definition()
    }
}

impl<T: Record> Collection<T> {
    /// Searches, the best result first.
    ///
    /// A text becomes a vector through the embedding client. Without a client the store gets the text, and makes the vector itself or
    /// refuses.
    ///
    /// # Errors
    ///
    /// The search has a mistake, the store cannot do it, or the embedding client or the store failed.
    pub async fn search(&self, search: Search) -> Result<SearchResults<T>> {
        mark_feature_used(features::VECTOR_STORES);
        let include_vectors = search.include_vectors;
        let provider_options = search.provider_options.clone();
        let request = self.to_raw(search).await;
        let request = request.map_err(|error| wrap(error, "Vector search failed"))?;
        let results = self.raw.search(request, &provider_options).await;
        let results = results.map_err(|error| wrap(error, "Vector search failed"))?;
        let definition = Arc::clone(Collection::definition(self));
        Ok(results.map_results(move |result| {
            let result = result.map_err(|error| wrap(error, "Vector search iteration failed"))?;
            let record = decode(result.record, &definition, include_vectors).map_err(|error| {
                let message = format!(
                    "Vector search result conversion failed: {}",
                    error.message()
                );
                Error::new(ErrorKind::IntegrationInvalidResponse, message).with_source(error)
            })?;
            Ok(SearchResult::new(record, result.score))
        }))
    }

    async fn to_raw(&self, search: Search) -> Result<RawSearch> {
        let wrong = |message: String| Err(Error::new(ErrorKind::InvalidValue, message));
        self.raw.capabilities().check_mode(search.mode)?;
        check_top(search.top)?;
        if search.mode == SearchMode::KeywordHybrid && search.input.is_none() {
            return wrong("Keyword-hybrid search requires values.".to_owned());
        }
        if search
            .score_threshold
            .is_some_and(|score| !score.is_finite())
        {
            return wrong("score_threshold must be a finite number.".to_owned());
        }
        let definition = Collection::definition(self);
        let filter = match &search.filter {
            Some(filter) => Some(to_condition(filter, definition)?),
            None => None,
        };
        let field = definition.vector(search.vector_field.as_deref());
        if let (Some(name), None) = (&search.vector_field, field) {
            return wrong(format!(
                "Vector field '{name}' was not found in the collection definition."
            ));
        }
        if let Some(name) = &search.keyword_field
            && definition.field(name).is_none()
        {
            return wrong(format!(
                "Keyword field '{name}' was not found in the collection definition."
            ));
        }
        let mut vector = search.vector.clone();
        if vector.is_none() {
            vector = self.embed_query(&search, field).await?;
        }
        if let Some((field, settings)) = field {
            let place = || format!("Query vector field '{}'", field.name());
            vector = vector
                .map(|vector| fit(vector, settings, place))
                .transpose()?;
        }
        Ok(RawSearch {
            mode: search.mode,
            input: search.input,
            vector,
            vector_field: field.map(|(field, _)| field.name().to_owned()),
            keyword_field: search.keyword_field,
            filter,
            top: search.top,
            skip: search.skip,
            score_threshold: search.score_threshold,
            include_vectors: search.include_vectors,
        })
    }

    async fn embed_query(
        &self,
        search: &Search,
        field: Option<(&Field, &VectorField)>,
    ) -> Result<Option<Vector>> {
        let needs = |what: &str| {
            Error::new(
                ErrorKind::InvalidValue,
                format!("Embedding options for a query requires {what}."),
            )
        };
        let has_options = search.embedding.is_some();
        let Some((field, settings)) = field else {
            return if has_options {
                Err(needs("a vector field"))
            } else {
                Ok(None)
            };
        };
        let Some(client) = self.embedder_of(settings) else {
            return if has_options {
                Err(needs("an embedding generator"))
            } else {
                Ok(None)
            };
        };
        let Some(input) = &search.input else {
            return Ok(None);
        };
        let options = options_for(field, settings, search.embedding.as_ref())?;
        let vectors = client.embed(std::slice::from_ref(input), &options).await?;
        let count = vectors.len();
        let mut vectors = vectors.into_iter();
        match (vectors.next(), vectors.next()) {
            (Some(only), None) => check_answer(only.vector).map(Some),
            _ => Err(Error::new(
                ErrorKind::IntegrationInvalidResponse,
                format!("Embedding client returned {count} vectors for one search value."),
            )),
        }
    }
}
