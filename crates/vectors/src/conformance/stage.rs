//! What each check needs: collections, records and questions.

use std::collections::BTreeSet;
use std::fmt::Debug;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::Suite;
use crate::collection::{Collection, List, Record, UpsertOptions};
use crate::definition::{Definition, Field, FieldType};
use crate::key::Key;
use crate::store::{Capabilities, VectorStore};
use crate::vector::Vector;

/// Why a check did not pass.
#[derive(Debug)]
pub(super) enum Failure {
    /// The store has a mistake.
    Wrong(String),
    /// The store does not have this, and it says so.
    NotThere(String),
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Wrong(format!("{:?}: {error}", error.kind()))
    }
}

pub(super) fn wrong<T>(text: impl Into<String>) -> Result<T, Failure> {
    Err(Failure::Wrong(text.into()))
}

/// A record with one field of each common type.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Item {
    pub(super) id: String,
    /// Its name in the store is another one.
    pub(super) title: String,
    pub(super) note: Option<String>,
    pub(super) rank: i64,
    pub(super) price: f64,
    pub(super) active: bool,
    pub(super) tags: Vec<String>,
    pub(super) made_at: String,
    #[serde(default)]
    pub(super) vector: Option<Vec<f32>>,
}

impl Item {
    pub(super) fn new(id: &str, title: &str, rank: i64, vector: [f32; 3]) -> Self {
        Self {
            id: id.to_owned(),
            title: title.to_owned(),
            note: None,
            rank,
            price: 1.5,
            active: true,
            tags: Vec::new(),
            made_at: format!("2026-03-{:02}T10:00:00Z", rank.clamp(1, 28)),
            vector: Some(vector.into()),
        }
    }

    pub(super) fn without_vector(&self) -> Self {
        Self {
            vector: None,
            ..self.clone()
        }
    }
}

/// Five records. The first one is nearest to `[1, 0, 0]`, the last one is the farthest.
pub(super) fn items() -> Vec<Item> {
    vec![
        Item {
            note: Some("red fox".to_owned()),
            tags: vec!["animal".to_owned(), "red".to_owned()],
            ..Item::new("a", "Fox in the snow", 3, [1.0, 0.0, 0.0])
        },
        Item {
            price: 2.25,
            tags: vec!["animal".to_owned()],
            ..Item::new("b", "Owl at night", 1, [0.8, 0.6, 0.0])
        },
        Item {
            note: Some("blue".to_owned()),
            active: false,
            tags: vec!["sea".to_owned(), "blue".to_owned()],
            ..Item::new("c", "Whale song", 2, [0.6, 0.8, 0.0])
        },
        Item {
            note: Some(String::new()),
            price: 0.0,
            ..Item::new("d", "fox and owl", 2, [0.0, 1.0, 0.0])
        },
        Item {
            price: -4.0,
            active: false,
            tags: vec!["red".to_owned()],
            ..Item::new("e", "Stone", 5, [-0.6, 0.8, 0.0])
        },
    ]
}

pub(super) struct Stage<'a> {
    pub(super) store: &'a dyn VectorStore,
    pub(super) suite: &'a Suite,
    names: Mutex<Vec<String>>,
    notes: Mutex<BTreeSet<String>>,
}

impl<'a> Stage<'a> {
    pub(super) fn new(store: &'a dyn VectorStore, suite: &'a Suite) -> Self {
        Self {
            store,
            suite,
            names: Mutex::default(),
            notes: Mutex::default(),
        }
    }

    pub(super) fn into_notes(self) -> BTreeSet<String> {
        self.notes
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn note(&self, error: &Error) {
        let mut notes = self.notes.lock().unwrap_or_else(PoisonError::into_inner);
        notes.insert(error.message().to_owned());
    }

    /// The fields of [`Item`], with a change for one check.
    pub(super) fn item_definition(&self, change: impl Fn(Field) -> Field) -> Result<Definition> {
        let fields = [
            Field::key("id", FieldType::Text),
            Field::data("title", FieldType::Text)
                .stored_as("title_text")
                .indexed()
                .full_text_indexed(),
            Field::data("note", FieldType::Text).indexed(),
            Field::data("rank", FieldType::Integer).indexed(),
            Field::data("price", FieldType::Float).indexed(),
            Field::data("active", FieldType::Bool).indexed(),
            Field::data("tags", FieldType::list_of(FieldType::Text)).indexed(),
            Field::data("made_at", FieldType::DateTime).indexed(),
            Field::vector("vector", 3),
        ];
        self.definition(fields.map(change))
    }

    pub(super) fn definition(&self, fields: impl IntoIterator<Item = Field>) -> Result<Definition> {
        Definition::new(fields.into_iter().map(|field| (self.suite.adapt)(field)))
    }

    /// Opens a collection with a new name. It is not there yet.
    pub(super) fn open<T: Record>(&self, definition: Definition) -> Result<Collection<T>> {
        let name = format!("conformance_{}", Uuid::new_v4().simple());
        let mut names = self.names.lock().unwrap_or_else(PoisonError::into_inner);
        names.push(name.clone());
        Collection::open(self.store, name.as_str(), Arc::new(definition))
    }

    /// A collection with these items.
    pub(super) async fn with_items(&self, items: &[Item]) -> Result<Collection<Item>, Failure> {
        let collection = self.open(self.item_definition(|field| field)?)?;
        collection.ensure_exists().await?;
        self.write(&collection, items).await?;
        Ok(collection)
    }

    /// Writes records with their vectors, and waits until the store shows them.
    pub(super) async fn write<T: Record>(
        &self,
        collection: &Collection<T>,
        records: &[T],
    ) -> Result<Vec<Key>, Failure> {
        let keys = collection
            .upsert_with(records, &UpsertOptions::keep_vectors())
            .await?;
        if keys.len() != records.len() {
            return wrong("An upsert must give one key for each record.");
        }
        let (wanted, count) = (&keys, records.len());
        self.same("the number of written records", count, || async move {
            Ok(collection.get(wanted).await?.len())
        })
        .await?;
        Ok(keys)
    }

    /// Asks until the answer is the expected one, or the time is over.
    pub(super) async fn same<T, F>(
        &self,
        what: &str,
        expected: T,
        ask: impl Fn() -> F,
    ) -> Result<(), Failure>
    where
        T: PartialEq + Debug,
        F: Future<Output = Result<T>>,
    {
        let start = Instant::now();
        loop {
            let answer = ask().await?;
            if answer == expected {
                return Ok(());
            }
            if start.elapsed() >= self.suite.patience {
                return wrong(format!("{what}: expected {expected:?}, got {answer:?}"));
            }
            tokio::time::sleep(self.suite.patience / 20).await;
        }
    }

    pub(super) fn capabilities(&self) -> Result<Capabilities> {
        let collection: Collection<Item> = self.open(self.item_definition(|field| field)?)?;
        Ok(collection.raw().capabilities().clone())
    }

    /// Deletes all collections of this check.
    pub(super) async fn clean(&self) {
        let names = std::mem::take(&mut *self.names.lock().unwrap_or_else(PoisonError::into_inner));
        for name in names {
            // The check itself found a store that cannot delete.
            let _ = self.store.delete_collection(&name, &JsonMap::new()).await;
        }
    }
}

/// The ids of the records of a list, sorted.
pub(super) async fn ids(collection: &Collection<Item>, list: List) -> Result<Vec<String>> {
    let mut ids = ids_in_order(collection, list).await?;
    ids.sort_unstable();
    Ok(ids)
}

pub(super) async fn ids_in_order(collection: &Collection<Item>, list: List) -> Result<Vec<String>> {
    let records = collection.list(list).await?;
    Ok(records.into_iter().map(|item| item.id).collect())
}

/// A store can refuse what it does not have, but only with this kind of error.
pub(super) fn is_refused(error: &Error) -> bool {
    error.kind() == ErrorKind::Unsupported
}

/// The same vector as a list of 32 bit floats.
pub(super) fn floats(vector: &Vector) -> Vec<f32> {
    vector.to_f32().unwrap_or_default()
}
