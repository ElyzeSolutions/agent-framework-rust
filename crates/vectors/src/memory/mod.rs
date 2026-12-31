//! A store that keeps its records in this process.

mod collection;
mod score;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use agent_framework_core::BoxFuture;
use agent_framework_types::{Error, ErrorKind, JsonMap, Result};

use crate::definition::{Definition, Element, FieldType, Metric};
use crate::store::{Capabilities, RawCollection, VectorStore};
#[cfg(feature = "conformance")]
use crate::vector::Vector;
use collection::{InMemoryCollection, State, lock, no_options};

const STORE: &str = "InMemoryCollection";

/// A store that keeps its records in this process, for tests and small programs.
///
/// A search compares every record. The default metric is the cosine distance, so there a smaller score is better. The metadata of a search
/// has `in_memory_total_count`: the number of matches before `skip` and `top`.
///
/// A clone is the same store. Collections with the same name in one store share their records.
#[derive(Debug, Clone, Default)]
pub struct InMemoryStore {
    collections: Arc<Mutex<BTreeMap<String, Arc<State>>>>,
}

impl InMemoryStore {
    /// A store without collections.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

/// The score of two vectors, as the measure for other stores.
#[cfg(feature = "conformance")]
pub(crate) fn score_of(query: &Vector, stored: &Vector, metric: &Metric) -> Result<f64> {
    score::Scorer::new(query, metric)?.score(stored)
}

fn capabilities() -> Capabilities {
    Capabilities::new(STORE)
        .key_types([FieldType::Text, FieldType::Integer, FieldType::Uuid])
        .elements([
            Element::Float16,
            Element::Float32,
            Element::Float64,
            Element::Int8,
            Element::Int16,
            Element::Int32,
            Element::Int64,
            Element::Uint8,
            Element::Uint16,
            Element::Uint32,
            Element::Uint64,
        ])
        .metrics([
            Metric::Default,
            Metric::CosineSimilarity,
            Metric::CosineDistance,
            Metric::DotProduct,
            Metric::NegativeDotProduct,
            Metric::EuclideanDistance,
            Metric::EuclideanSquaredDistance,
            Metric::Manhattan,
            Metric::Hamming,
        ])
        .auto_key_types([FieldType::Text, FieldType::Uuid])
}

impl VectorStore for InMemoryStore {
    fn collection(
        &self,
        name: &str,
        definition: Arc<Definition>,
    ) -> Result<Arc<dyn RawCollection>> {
        let capabilities = capabilities();
        capabilities.check(&definition)?;
        let mut collections = lock(&self.collections);
        let state = collections
            .entry(name.to_owned())
            .or_insert_with(|| Arc::new(State::new(&definition)));
        if !state.has_fields_of(&definition) {
            return Err(Error::new(
                ErrorKind::InvalidValue,
                format!("Collection '{name}' is already registered with another definition."),
            ));
        }
        Ok(Arc::new(InMemoryCollection {
            name: name.to_owned(),
            definition,
            capabilities,
            state: Arc::clone(state),
        }))
    }

    fn list_collections<'a>(
        &'a self,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<String>>> {
        Box::pin(async move {
            no_options(provider_options)?;
            let collections = lock(&self.collections);
            let existing = collections.iter().filter(|(_, state)| state.exists());
            Ok(existing.map(|(name, _)| name.clone()).collect())
        })
    }

    fn delete_collection<'a>(
        &'a self,
        name: &'a str,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            no_options(provider_options)?;
            if let Some(state) = lock(&self.collections).get(name) {
                state.delete();
            }
            Ok(())
        })
    }
}
