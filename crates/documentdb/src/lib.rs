//! Azure `DocumentDB` as a vector store.
//!
//! [`DocumentDbStore`] keeps records as documents and finds them with the vector indexes of the service. The service speaks the protocol of
//! MongoDB, so the driver is the same as the one of the crate for MongoDB. The search is another one.
//!
//! ```no_run
//! use agent_framework_documentdb::{DocumentDbSettings, DocumentDbStore};
//! use agent_framework_vectors::{Collection, Definition, Field, FieldType, Filter, Search};
//! use serde_json::{Map, Value};
//!
//! # async fn run() -> agent_framework_types::Result<()> {
//! let store = DocumentDbStore::connect(&DocumentDbSettings::from_environment()?).await?;
//! let hotels = Definition::new([
//!     Field::key("id", FieldType::Text),
//!     Field::data("name", FieldType::Text),
//!     Field::data("city", FieldType::Text).indexed(),
//!     Field::vector("text", 1536),
//! ])?;
//! let hotels = Collection::<Map<String, Value>>::open(&store, "hotels", hotels)?;
//! hotels.ensure_exists().await?;
//! let near = Search::vector(vec![0.1_f32; 1536]).filter(Filter::eq("city", "Geneva"));
//! let results = hotels.search(near).await?.collect().await?;
//! # Ok(())
//! # }
//! ```
//!
//! # Filters
//!
//! A list and a search take the same filters, on the key and on data fields with
//! [`Field::indexed`](agent_framework_vectors::Field::indexed). Tests for a part of a text are not possible.
//!
//! # Options
//!
//! - A vector field: `azure_documentdb` with the numbers of its index. `num_lists` for [`IndexKind::IvfFlat`], which is also the default;
//!   `m` and `ef_construction` for [`IndexKind::Hnsw`]; `max_degree` and `l_build` for [`IndexKind::DiskAnn`].
//! - `ensure_exists`: `create_indexes`, `max_time_ms`.
//! - `search`: `k`, `max_time_ms`, and `n_probes`, `ef_search` or `l_search`, as the index has it.
//!
//! [`IndexKind::IvfFlat`]: agent_framework_vectors::IndexKind::IvfFlat
//! [`IndexKind::Hnsw`]: agent_framework_vectors::IndexKind::Hnsw
//! [`IndexKind::DiskAnn`]: agent_framework_vectors::IndexKind::DiskAnn

mod collection;
mod filter;
mod index;
mod record;
mod schema;
mod search;
mod settings;
mod store;

use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::read_options;
use serde::Deserialize;

/// The driver. Its types are a part of this crate, so a program needs the same version.
pub use agent_framework_mongodb::{driver::MongoError, mongodb};
pub use settings::DocumentDbSettings;
pub use store::DocumentDbStore;

/// The name of the store in messages.
const STORE: &str = "Azure DocumentDB";

fn wrong<T>(text: impl Into<String>) -> Result<T> {
    Err(Error::new(ErrorKind::InvalidValue, text))
}

fn unsupported<T>(text: impl Into<String>) -> Result<T> {
    Err(Error::new(ErrorKind::Unsupported, text))
}

/// For an operation that has no options.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct None {}

fn no_options(options: &JsonMap) -> Result<()> {
    read_options::<None>(options).map(drop)
}

/// A whole number of an option, between two limits.
fn limited(value: i64, name: &str, smallest: i64, biggest: i64) -> Result<i64> {
    if (smallest..=biggest).contains(&value) {
        return Ok(value);
    }
    if biggest == i64::MAX {
        return wrong(format!("{name} must be at least {smallest}."));
    }
    wrong(format!("{name} must be between {smallest} and {biggest}."))
}

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
