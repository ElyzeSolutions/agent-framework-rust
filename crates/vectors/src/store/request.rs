//! Requests to a store.

use std::fmt;

use agent_framework_types::Content;

use crate::definition::{Definition, Field, VectorField};
use crate::filter::Condition;
use crate::vector::Vector;

/// The kind of a search.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum SearchMode {
    /// Near vectors.
    #[default]
    Vector,
    /// Near vectors and the words of the text together.
    KeywordHybrid,
}

impl fmt::Display for SearchMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Vector => "vector",
            Self::KeywordHybrid => "keyword_hybrid",
        })
    }
}

/// The direction of a list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Order {
    /// The smallest value first. Null comes last.
    #[default]
    Ascending,
    /// The biggest value first. Null comes last here too.
    Descending,
}

/// Reads records without a search.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ListRequest {
    /// Which records.
    pub filter: Option<Condition>,
    /// The most records.
    pub top: usize,
    /// How many records to leave out at the start.
    pub skip: usize,
    /// The order: the first field counts most, null comes last. Without it the store decides; the order is then the same for each page, so
    /// that a reader can go through all records.
    pub order_by: Vec<(Field, Order)>,
    /// Give the vectors too.
    pub include_vectors: bool,
}

/// A search.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct RawSearch {
    /// The kind.
    pub mode: SearchMode,
    /// What the caller looks for. With a vector it is only needed for the words of a hybrid search.
    pub input: Option<Content>,
    /// The vector. `None`: the program has no embedding client, so the store makes the vector from the input, or refuses.
    pub vector: Option<Vector>,
    /// The vector field, by its name in the record. `None`: the definition has no vector field.
    pub vector_field: Option<String>,
    /// The field with the words for a hybrid search, by its name in the record. `None`: all full text fields.
    pub keyword_field: Option<String>,
    /// Which records.
    pub filter: Option<Condition>,
    /// The most results.
    pub top: usize,
    /// How many results to leave out at the start.
    pub skip: usize,
    /// The worst score that is good enough, with the direction of the metric.
    pub score_threshold: Option<f64>,
    /// Give the vectors too.
    pub include_vectors: bool,
}

impl RawSearch {
    /// The vector field with its settings.
    #[must_use]
    pub fn vector_field<'a>(
        &self,
        definition: &'a Definition,
    ) -> Option<(&'a Field, &'a VectorField)> {
        definition.vector(Some(self.vector_field.as_deref()?))
    }

    /// The input as a text.
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        self.input.as_ref()?.as_text()
    }
}
