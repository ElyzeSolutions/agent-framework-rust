//! What a caller can say about an operation.

use std::collections::BTreeMap;

use agent_framework_types::{Content, JsonMap};
use serde_json::Value;

use crate::Vector;
use crate::embedding::EmbeddingOptions;
use crate::filter::Filter;
use crate::store::{Order, SearchMode};

/// Which vectors the framework makes in an upsert.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum Generate {
    /// All. The vector field of a record holds the text for it, see [`Vector::source`].
    #[default]
    All,
    /// None: the records have their vectors, or the store makes them.
    None,
    /// Only the ones of these fields.
    Only(Vec<String>),
}

/// The options for the embedding client.
#[derive(Debug, Clone, PartialEq, Default)]
#[non_exhaustive]
pub enum EmbeddingChoice {
    /// The client decides.
    #[default]
    Default,
    /// One set for all vector fields. The number of dimensions always comes from the field.
    All(EmbeddingOptions),
    /// One set for each named field.
    ByField(BTreeMap<String, EmbeddingOptions>),
}

/// Options of an upsert.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct UpsertOptions {
    /// Which vectors the framework makes.
    pub generate: Generate,
    /// The options for the embedding client.
    pub embedding: EmbeddingChoice,
    /// Options of the store for this call.
    pub provider_options: JsonMap,
}

impl UpsertOptions {
    /// The framework makes all vectors.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The records have their vectors already.
    #[must_use]
    pub fn keep_vectors() -> Self {
        Self::default().generate(Generate::None)
    }

    /// Sets which vectors the framework makes.
    #[must_use]
    pub fn generate(mut self, generate: Generate) -> Self {
        self.generate = generate;
        self
    }

    /// Sets the options for the embedding client.
    #[must_use]
    pub fn embedding(mut self, options: EmbeddingOptions) -> Self {
        self.embedding = EmbeddingChoice::All(options);
        self
    }

    /// Sets the options for the embedding client for one vector field. Options for all fields go away.
    #[must_use]
    pub fn embedding_of(mut self, field: impl Into<String>, options: EmbeddingOptions) -> Self {
        let mut fields = match self.embedding {
            EmbeddingChoice::ByField(fields) => fields,
            _ => BTreeMap::new(),
        };
        fields.insert(field.into(), options);
        self.embedding = EmbeddingChoice::ByField(fields);
        self
    }

    /// Sets an option of the store.
    #[must_use]
    pub fn provider_option(mut self, name: impl Into<String>, value: impl Into<Value>) -> Self {
        self.provider_options.insert(name.into(), value.into());
        self
    }
}

/// Options of a get.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct GetOptions {
    /// Give the vectors too.
    pub include_vectors: bool,
    /// Options of the store for this call.
    pub provider_options: JsonMap,
}

impl GetOptions {
    /// Without vectors.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Give the vectors too.
    #[must_use]
    pub fn include_vectors(mut self) -> Self {
        self.include_vectors = true;
        self
    }

    /// Sets an option of the store.
    #[must_use]
    pub fn provider_option(mut self, name: impl Into<String>, value: impl Into<Value>) -> Self {
        self.provider_options.insert(name.into(), value.into());
        self
    }
}

/// Reads records without a search: ten records, when the caller says nothing else.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct List {
    pub(crate) filter: Option<Filter>,
    pub(crate) top: usize,
    pub(crate) skip: usize,
    pub(crate) order_by: Vec<(String, Order)>,
    pub(crate) include_vectors: bool,
    pub(crate) provider_options: JsonMap,
}

impl Default for List {
    fn default() -> Self {
        Self {
            filter: None,
            top: 10,
            skip: 0,
            order_by: Vec::new(),
            include_vectors: false,
            provider_options: JsonMap::new(),
        }
    }
}

impl List {
    /// The first ten records.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets which records.
    pub fn filter(mut self, filter: impl Into<Option<Filter>>) -> Self {
        self.filter = filter.into();
        self
    }

    /// Sets the most records.
    pub fn top(mut self, top: usize) -> Self {
        self.top = top;
        self
    }

    /// Sets how many records to leave out at the start.
    pub fn skip(mut self, skip: usize) -> Self {
        self.skip = skip;
        self
    }

    /// Adds a field for the order. The first one counts most.
    pub fn order_by(mut self, field: impl Into<String>, order: Order) -> Self {
        self.order_by.push((field.into(), order));
        self
    }

    /// Give the vectors too.
    pub fn include_vectors(mut self) -> Self {
        self.include_vectors = true;
        self
    }

    /// Sets an option of the store.
    pub fn provider_option(mut self, name: impl Into<String>, value: impl Into<Value>) -> Self {
        self.provider_options.insert(name.into(), value.into());
        self
    }
}

/// A search: three results, when the caller says nothing else.
#[derive(Debug, Clone, PartialEq)]
#[must_use]
pub struct Search {
    pub(crate) mode: SearchMode,
    pub(crate) input: Option<Content>,
    pub(crate) vector: Option<Vector>,
    pub(crate) vector_field: Option<String>,
    pub(crate) keyword_field: Option<String>,
    pub(crate) filter: Option<Filter>,
    pub(crate) top: usize,
    pub(crate) skip: usize,
    pub(crate) score_threshold: Option<f64>,
    pub(crate) include_vectors: bool,
    pub(crate) embedding: Option<EmbeddingOptions>,
    pub(crate) provider_options: JsonMap,
}

impl Search {
    fn new(input: Option<Content>, vector: Option<Vector>) -> Self {
        Self {
            mode: SearchMode::Vector,
            input,
            vector,
            vector_field: None,
            keyword_field: None,
            filter: None,
            top: 3,
            skip: 0,
            score_threshold: None,
            include_vectors: false,
            embedding: None,
            provider_options: JsonMap::new(),
        }
    }

    /// Searches for a text. The embedding client makes the vector, or else the store.
    pub fn text(text: impl Into<String>) -> Self {
        Self::new(Some(Content::text(text)), None)
    }

    /// Searches for a content, for example an image.
    pub fn content(content: Content) -> Self {
        Self::new(Some(content), None)
    }

    /// Searches near a vector.
    pub fn vector(vector: impl Into<Vector>) -> Self {
        Self::new(None, Some(vector.into()))
    }

    /// Uses this vector, and the text only for its words.
    pub fn with_vector(mut self, vector: impl Into<Vector>) -> Self {
        self.vector = Some(vector.into());
        self
    }

    /// Uses the words of the text too.
    pub fn hybrid(self) -> Self {
        self.mode(SearchMode::KeywordHybrid)
    }

    /// Sets the kind of the search.
    pub fn mode(mut self, mode: SearchMode) -> Self {
        self.mode = mode;
        self
    }

    /// Sets the vector field. Without it the search uses the first one.
    pub fn vector_field(mut self, name: impl Into<String>) -> Self {
        self.vector_field = Some(name.into());
        self
    }

    /// Sets the field with the words for a hybrid search. Without it the search uses all full text fields.
    pub fn keyword_field(mut self, name: impl Into<String>) -> Self {
        self.keyword_field = Some(name.into());
        self
    }

    /// Sets which records.
    pub fn filter(mut self, filter: impl Into<Option<Filter>>) -> Self {
        self.filter = filter.into();
        self
    }

    /// Sets the most results.
    pub fn top(mut self, top: usize) -> Self {
        self.top = top;
        self
    }

    /// Sets how many results to leave out at the start.
    pub fn skip(mut self, skip: usize) -> Self {
        self.skip = skip;
        self
    }

    /// Sets the worst score that is good enough. Its meaning comes from the metric of the field: with a distance a smaller score is better.
    pub fn score_threshold(mut self, score: impl Into<Option<f64>>) -> Self {
        self.score_threshold = score.into();
        self
    }

    /// Give the vectors too.
    pub fn include_vectors(mut self) -> Self {
        self.include_vectors = true;
        self
    }

    /// Sets the options for the embedding client. With a ready vector they have no effect.
    pub fn embedding(mut self, options: impl Into<Option<EmbeddingOptions>>) -> Self {
        self.embedding = options.into();
        self
    }

    /// Sets an option of the store.
    pub fn provider_option(mut self, name: impl Into<String>, value: impl Into<Value>) -> Self {
        self.provider_options.insert(name.into(), value.into());
        self
    }

    /// The input, for an own [`VectorSearch`](crate::VectorSearch).
    #[must_use]
    pub fn input(&self) -> Option<&Content> {
        self.input.as_ref()
    }

    /// The filter, for an own [`VectorSearch`](crate::VectorSearch). It is not checked.
    #[must_use]
    pub fn filter_ref(&self) -> Option<&Filter> {
        self.filter.as_ref()
    }

    /// The most results and the results to leave out, for an own [`VectorSearch`](crate::VectorSearch).
    #[must_use]
    pub fn page(&self) -> (usize, usize) {
        (self.top, self.skip)
    }
}
