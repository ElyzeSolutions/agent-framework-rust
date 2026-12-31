//! Reads and deletes documents by their keys.

use std::collections::HashMap;

use agent_framework_types::Result;
use agent_framework_vectors::store::partly_written;
use futures_util::TryStreamExt;
use mongodb::bson::{Bson, Document, doc};
use mongodb::{Collection, Cursor, Database};

use super::MongoError;
use super::write::twice;

/// So many keys go into one command.
const KEYS_AT_ONCE: usize = 1000;

/// True when the database has a collection with this name.
///
/// # Errors
///
/// The server refused the question.
pub async fn collection_exists(store: &str, database: &Database, name: &str) -> Result<bool> {
    let names = database
        .list_collection_names()
        .filter(doc! { "name": name });
    let names = names.await;
    let names = names.map_err(|error| MongoError::of_driver(store, error))?;
    Ok(names.iter().any(|known| known == name))
}

/// Reads a cursor to its end.
///
/// # Errors
///
/// The server failed on the way.
pub async fn read_all(
    store: &str,
    cursor: Result<Cursor<Document>, mongodb::error::Error>,
) -> Result<Vec<Document>> {
    let failed = |error| MongoError::of_driver(store, error);
    let documents = cursor.map_err(failed)?.try_collect().await;
    Ok(documents.map_err(failed)?)
}

/// Two numbers with the same value are the same key for the server.
fn same_number(id: &Bson) -> Bson {
    match id {
        Bson::Int32(number) => Bson::Int64((*number).into()),
        Bson::Double(number) if number.fract() == 0.0 && number.abs() < 9e15 => {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "the number is whole and in the range"
            )]
            let whole = *number as i64;
            Bson::Int64(whole)
        }
        other => other.clone(),
    }
}

/// Reads the documents with these keys, in the order of the keys. A missing key gives nothing.
///
/// # Errors
///
/// The server failed.
pub async fn read_keys(
    store: &str,
    collection: &Collection<Document>,
    keys: &[Bson],
    projection: Document,
) -> Result<Vec<Document>> {
    let mut found = HashMap::with_capacity(keys.len());
    for part in keys.chunks(KEYS_AT_ONCE) {
        let cursor = collection.find(doc! { "_id": { "$in": part.to_vec() } });
        let cursor = cursor.projection(projection.clone()).await;
        for document in read_all(store, cursor).await? {
            let id = same_number(document.get("_id").unwrap_or(&Bson::Null));
            found.insert(id, document);
        }
    }
    let documents = keys.iter().filter_map(|key| found.get(&same_number(key)));
    Ok(documents.cloned().collect())
}

/// Deletes the documents with these keys. A missing key is no error.
///
/// # Errors
///
/// The server failed. The text says how many keys are done.
pub async fn delete_keys(
    store: &str,
    collection: &Collection<Document>,
    keys: &[Bson],
) -> Result<()> {
    let mut done = 0;
    for part in keys.chunks(KEYS_AT_ONCE) {
        let filter = doc! { "_id": { "$in": part.to_vec() } };
        let deleted = twice(|| async {
            let deleted = collection.delete_many(filter.clone()).await;
            deleted.map_err(|error| MongoError::of_driver(store, error))
        });
        let deleted = deleted.await;
        deleted.map_err(|error| partly_written(error.into(), done, keys.len()))?;
        done += part.len();
    }
    Ok(())
}

/// Deletes a collection when it is there.
///
/// # Errors
///
/// The server failed.
pub async fn delete_collection(store: &str, database: &Database, name: &str) -> Result<()> {
    if !collection_exists(store, database, name).await? {
        return Ok(());
    }
    let dropped = database.collection::<Document>(name).drop().await;
    Ok(dropped.map_err(|error| MongoError::of_driver(store, error))?)
}

/// Makes a collection when it is not there. Another program can make it in the same moment.
///
/// # Errors
///
/// The server failed.
pub async fn create_collection(store: &str, database: &Database, name: &str) -> Result<()> {
    if collection_exists(store, database, name).await? {
        return Ok(());
    }
    let Err(error) = database.create_collection(name).await else {
        return Ok(());
    };
    if collection_exists(store, database, name).await? {
        return Ok(());
    }
    Err(MongoError::of_driver(store, error).into())
}
