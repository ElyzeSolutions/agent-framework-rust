//! MongoDB as a vector store.
//!
//! [`MongoStore`] keeps records as documents and finds them with MongoDB Vector Search. That needs MongoDB Atlas, or a server of your own
//! with the search process.
//!
//! ```no_run
//! use agent_framework_mongodb::{MongoSettings, MongoStore};
//! use agent_framework_vectors::{Collection, Definition, Field, FieldType, Filter, Search};
//! use serde_json::{Map, Value};
//!
//! # async fn run() -> agent_framework_types::Result<()> {
//! let store = MongoStore::connect(&MongoSettings::from_environment()?).await?;
//! let hotels = Definition::new([
//!     Field::key("id", FieldType::Integer),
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
//! # Keys
//!
//! The key is the `_id` of the document. It is a text, a whole number, or an `ObjectId`: `FieldType::Other("ObjectId".into())`. In JSON an
//! `ObjectId` is its 24 hexadecimal letters. Only this type can be made by the store.
//!
//! # Filters
//!
//! A list takes nearly every filter. A search takes a filter only on the key and on data fields with
//! [`Field::indexed`](agent_framework_vectors::Field::indexed), and only `eq`, `in`, `between` and the four comparisons, because the vector
//! index does not know null and lists in the same way.
//!
//! # Options
//!
//! - A vector field: `mongodb` with `{"index_name": "…"}`.
//! - `ensure_exists`: `create_indexes`, `index_timeout` and `poll_interval`, both in seconds. A new index is ready only after some time.
//! - `upsert`: `ordered`, `bypass_document_validation`.
//! - `search`: `exact`, `num_candidates`.
//!
//! The score of a match is the one of the service, between 0 and 1. A threshold is one too.

mod collection;
pub mod driver;
mod filter;
mod index;
mod prefilter;
mod record;
mod schema;
mod search;
mod settings;
mod store;

use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::read_options;
use serde::Deserialize;

/// The driver. Its types are a part of this crate, so a program needs the same version.
pub use mongodb;
pub use settings::MongoSettings;
pub use store::MongoStore;

/// The name of the store in messages.
const STORE: &str = "MongoDB";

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

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
