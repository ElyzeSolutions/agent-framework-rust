//! The vector indexes of a collection.

use std::time::Duration;

use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::{Definition, Field, read_options};
use mongodb::bson::{Bson, Document, doc};
use mongodb::{Collection, SearchIndexModel, SearchIndexType};
use serde::Deserialize;
use tokio::time::{Instant, sleep};

use crate::driver::{ID, MongoError, read_all};
use crate::schema::VectorPlace;
use crate::{STORE, wrong};

const PATIENCE: f64 = 120.0;
const PAUSE: f64 = 0.5;

/// The options of `ensure_exists`. `null` is the same as no option.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct EnsureOptions {
    create_indexes: Option<bool>,
    index_timeout: Option<f64>,
    poll_interval: Option<f64>,
}

/// How long to wait for an index.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Patience {
    seconds: f64,
    timeout: Duration,
    pause: Duration,
}

fn seconds(value: f64, name: &str) -> Result<Duration> {
    if !value.is_finite() || value <= 0.0 {
        return wrong(format!("{name} must be a positive finite number."));
    }
    // More than the clock can count is the same as no limit.
    Ok(Duration::try_from_secs_f64(value).unwrap_or(Duration::MAX))
}

/// Reads the options. `None`: make no indexes.
pub(crate) fn patience(options: &JsonMap) -> Result<Option<Patience>> {
    let options: EnsureOptions = read_options(options)?;
    let timeout = options.index_timeout.unwrap_or(PATIENCE);
    let patience = Patience {
        seconds: timeout,
        timeout: seconds(timeout, "index_timeout")?,
        pause: seconds(options.poll_interval.unwrap_or(PAUSE), "poll_interval")?,
    };
    Ok(options.create_indexes.unwrap_or(true).then_some(patience))
}

/// The index that a vector field needs. It can filter by the key and by each indexed data field.
fn index_for(place: &VectorPlace, definition: &Definition) -> Document {
    let dimensions = i64::try_from(place.dimensions).unwrap_or(i64::MAX);
    let vector = doc! {
        "type": "vector",
        "path": &place.name,
        "numDimensions": dimensions,
        "similarity": place.similarity,
    };
    let data = definition.data().filter(|field| field.is_indexed());
    let filters = [ID].into_iter().chain(data.map(Field::storage_name));
    let filters = filters.map(|path| doc! { "type": "filter", "path": path });
    let fields: Vec<_> = [vector].into_iter().chain(filters).collect();
    doc! { "fields": fields }
}

/// The parts of an index that change its meaning, in one order. The server adds others and can sort them in its own way.
fn meaning(index: &Document) -> Result<Vec<Vec<(String, String)>>> {
    let Ok(fields) = index.get_array("fields") else {
        return wrong("A MongoDB vector search index definition must contain a fields array.");
    };
    let mut all = Vec::with_capacity(fields.len());
    for field in fields {
        let Some(field) = field.as_document() else {
            return wrong("MongoDB vector search index fields must be documents.");
        };
        let known: Option<&[&str]> = match field.get_str("type") {
            Ok("filter") => Some(&["path", "type"]),
            Ok("vector") => Some(&["path", "type", "numDimensions", "similarity"]),
            _ => None,
        };
        let is_quantized = |name: &str, value: &Bson| {
            name == "quantization" && !matches!(value.as_str(), None | Some("none"))
        };
        let parts = field.iter().filter(|(name, value)| {
            known.is_none_or(|known| known.contains(&name.as_str())) || is_quantized(name, value)
        });
        let mut parts: Vec<_> = parts
            .map(|(name, value)| (name.clone(), text_of(value)))
            .collect();
        parts.sort_unstable();
        all.push(parts);
    }
    all.sort_unstable();
    Ok(all)
}

/// The same text for the same number of another type.
fn text_of(value: &Bson) -> String {
    match value {
        Bson::Int32(number) => number.to_string(),
        Bson::Int64(number) => number.to_string(),
        Bson::Double(number) => number.to_string(),
        other => other.to_string(),
    }
}

/// The index of one vector field.
pub(crate) struct VectorIndex<'a> {
    collection: &'a Collection<Document>,
    name: &'a str,
    expected: Document,
}

impl<'a> VectorIndex<'a> {
    pub(crate) fn new(
        collection: &'a Collection<Document>,
        place: &'a VectorPlace,
        definition: &Definition,
    ) -> Self {
        Self {
            collection,
            name: &place.index,
            expected: index_for(place, definition),
        }
    }

    async fn find(&self) -> Result<Option<Document>> {
        let indexes = self.collection.list_search_indexes().name(self.name).await;
        let mut indexes = read_all(STORE, indexes).await?;
        if indexes.len() > 1 {
            let text = format!("has more than one vector search index '{}'", self.name);
            return Err(MongoError::invalid(STORE, &text).into());
        }
        Ok(indexes.pop())
    }

    /// Compares an index with the one that the definition needs. False: the server does not show its parts yet.
    fn check(&self, index: &Document) -> Result<bool> {
        let name = self.name;
        let is_vector = match index.get("type") {
            None | Some(Bson::Null) => true,
            Some(kind) => kind.as_str() == Some("vectorSearch"),
        };
        if index.get_str("name").ok() != Some(name) || !is_vector {
            return wrong(format!(
                "Existing MongoDB search index '{name}' has an incompatible type."
            ));
        }
        let parts = [index.get("latestDefinition"), index.get("definition")];
        let mut parts = parts.into_iter().flatten().filter(|it| **it != Bson::Null);
        let Some(parts) = parts.next() else {
            return Ok(false);
        };
        let is_same = match parts.as_document() {
            Some(parts) => meaning(parts)? == meaning(&self.expected)?,
            None => false,
        };
        if !is_same {
            return wrong(format!(
                "Existing MongoDB vector search index '{name}' does not match the model definition."
            ));
        }
        Ok(true)
    }

    /// Makes the index when it is not there. It never changes one that is there.
    pub(crate) async fn ensure(&self) -> Result<()> {
        if let Some(index) = self.find().await? {
            return self.check(&index).map(drop);
        }
        let model = SearchIndexModel::builder()
            .name(self.name.to_owned())
            .index_type(SearchIndexType::VectorSearch)
            .definition(self.expected.clone())
            .build();
        let Err(error) = self.collection.create_search_index(model).await else {
            return Ok(());
        };
        // Another program can have made it in this moment.
        match self.find().await? {
            Some(index) => self.check(&index).map(drop),
            None => Err(MongoError::of_driver(STORE, error).into()),
        }
    }

    /// Waits until a search can use the index.
    pub(crate) async fn wait(&self, patience: Patience) -> Result<()> {
        let name = self.name;
        let end = Instant::now().checked_add(patience.timeout);
        let mut last = "unknown".to_owned();
        loop {
            if let Some(index) = self.find().await? {
                if self.check(&index)? && index.get_bool("queryable").unwrap_or(false) {
                    return Ok(());
                }
                let status = index.get_str("status").unwrap_or_default();
                status.clone_into(&mut last);
                let mut failures = ["FAILED", "DELETING"].into_iter();
                if let Some(status) = failures.find(|known| status.eq_ignore_ascii_case(known)) {
                    let text = format!(
                        "MongoDB vector search index '{name}' entered terminal status '{status}'."
                    );
                    return Err(Error::new(ErrorKind::Integration, text));
                }
            }
            let rest = end.map(|end| end.saturating_duration_since(Instant::now()));
            if rest == Some(Duration::ZERO) {
                let text = format!(
                    "MongoDB vector search index '{name}' was not queryable within {} seconds. Its last status was '{last}'.",
                    patience.seconds
                );
                return Err(Error::new(ErrorKind::TimedOut, text));
            }
            sleep(rest.map_or(patience.pause, |rest| rest.min(patience.pause))).await;
        }
    }
}
