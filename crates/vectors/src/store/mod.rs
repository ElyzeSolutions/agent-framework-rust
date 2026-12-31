//! The contract for the author of a store.
//!
//! A store is a crate for one database. It implements two traits:
//!
//! - [`VectorStore`]: opens, lists and deletes collections.
//! - [`RawCollection`]: the operations of one collection.
//!
//! A program never calls a `RawCollection` itself. It uses the typed [`Collection`](crate::Collection), which does the work that is the
//! same for all stores: it checks records, filters and options, makes the embeddings, checks the dimensions, and turns records into JSON
//! and back.
//!
//! # What the framework guarantees
//!
//! - The definition fits the [`Capabilities`] of the store.
//! - A [`Condition`] is checked. Its fields are in the definition, its values have the shape of the operator.
//! - Lists of keys and records are not empty. The records of an upsert have different keys. `top` is at least 1.
//! - A list of numbers has the dimensions of its field and the number type of its field.
//! - A keyword-hybrid search has an input.
//!
//! # What a store must do
//!
//! 1. Send each value as a parameter of the driver or as data of the request. **Never put a value into a query text.** When the service has
//!    only a text language, escape in one function, and let the conformance tests attack it.
//! 2. Quote names of collections and fields too. They come from the program, but they can hold any letter.
//! 3. Refuse what it cannot do with [`ErrorKind::Unsupported`](agent_framework_types::ErrorKind::Unsupported): a test, a metric, a
//!    threshold, an option. Never ignore it.
//! 4. Apply the filter and the threshold before `skip` and `top`.
//! 5. Follow the rules for null: a null fits [`Test::Ne`], [`Test::IsNull`] and [`Test::Exists`] and nothing else, and [`Condition::Not`]
//!    of a condition that does not fit is true. In SQL that needs `IS DISTINCT FROM` and `COALESCE(…, FALSE)`: a plain `NOT` of null is
//!    null, and the record would be lost.
//! 6. Give the keys of an upsert in the order of the records, and the records of a get in the order of the keys.
//! 7. Give every key and data field of the definition back, with null when it has no value.
//! 8. Cut a big batch into the parts that the service takes. When a later part fails, say in the error how many records are written:
//!    [`partly_written`] does it.
//! 9. Read the provider options with [`read_options`](crate::read_options), so that a wrong name is an error.
//! 10. Run the [conformance tests](crate::conformance) (feature `conformance`).

mod batch;
mod capabilities;
#[cfg(feature = "http")]
pub mod http;
mod record;
mod request;
mod results;
pub mod time;
mod values;

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_types::{JsonMap, Result};
use serde_json::Value;

pub use crate::filter::{Condition, FieldCondition, ProviderValue, Test};
pub use batch::partly_written;
pub use capabilities::Capabilities;
pub use record::StoredRecord;
pub use request::{ListRequest, Order, RawSearch, SearchMode};
pub use results::{SearchResult, SearchResults};
pub use values::{NumberRange, has_type, json_length};

use crate::definition::Definition;
use crate::key::Key;

/// The collections of one database.
pub trait VectorStore: Send + Sync {
    /// Opens a collection. It makes no request: the collection does not have to be there yet.
    ///
    /// The store checks its own rules for the definition here, for example the letters of a name. The framework has checked it against
    /// nothing yet: call [`Capabilities::check`].
    ///
    /// # Errors
    ///
    /// The definition or the name does not fit the store.
    fn collection(&self, name: &str, definition: Arc<Definition>)
    -> Result<Arc<dyn RawCollection>>;

    /// The names of all collections.
    fn list_collections<'a>(
        &'a self,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<String>>>;

    /// True when a collection with this name is there. A store with a direct question has its own version.
    fn collection_exists<'a>(
        &'a self,
        name: &'a str,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            let names = self.list_collections(provider_options).await?;
            Ok(names.iter().any(|known| known == name))
        })
    }

    /// Deletes a collection with its records. No error when it is not there.
    fn delete_collection<'a>(
        &'a self,
        name: &'a str,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<()>>;
}

/// The operations of one collection.
///
/// `provider_options` are the options of the caller for this one call, for example a partition key or a time limit. A store that has none
/// refuses a map that is not empty.
pub trait RawCollection: Send + Sync {
    /// The name in the database.
    fn name(&self) -> &str;

    /// The fields.
    fn definition(&self) -> &Arc<Definition>;

    /// What the store can do.
    fn capabilities(&self) -> &Capabilities;

    /// The JSON schema of a key, for a model that names a record. A store with a type of its own for keys has its own version.
    ///
    /// # Errors
    ///
    /// The type of the key has no JSON schema.
    fn key_json_schema(&self) -> Result<Value> {
        Key::json_schema(self.definition().key_type())
    }

    /// True when the collection is there.
    fn exists<'a>(&'a self, provider_options: &'a JsonMap) -> BoxFuture<'a, Result<bool>>;

    /// Makes the collection with its indexes when it is not there.
    ///
    /// A collection that is there stays as it is. When the store can see that it has other fields, it gives an error.
    fn ensure_exists<'a>(&'a self, provider_options: &'a JsonMap) -> BoxFuture<'a, Result<()>>;

    /// Deletes the collection with its records. No error when it is not there.
    fn ensure_deleted<'a>(&'a self, provider_options: &'a JsonMap) -> BoxFuture<'a, Result<()>>;

    /// Writes records. A record with the same key is replaced as a whole. Gives the keys in the order of the records.
    ///
    /// A record without a key needs one from the store, when the definition allows it.
    fn upsert<'a>(
        &'a self,
        records: Vec<StoredRecord>,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<Key>>>;

    /// Reads records by key, in the order of the keys. A missing key gives no record.
    fn get<'a>(
        &'a self,
        keys: &'a [Key],
        include_vectors: bool,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<StoredRecord>>>;

    /// Reads records by a filter.
    fn list<'a>(
        &'a self,
        request: ListRequest,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<StoredRecord>>>;

    /// Deletes records. A missing key is no error.
    fn delete<'a>(
        &'a self,
        keys: &'a [Key],
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<()>>;

    /// Searches, the best match first. The score has the meaning of the metric.
    fn search<'a>(
        &'a self,
        request: RawSearch,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<SearchResults<StoredRecord>>>;
}
