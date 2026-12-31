//! Qdrant as a vector store for Agent Framework for Rust.
//!
//! [`QdrantStore`] implements [`VectorStore`](agent_framework_vectors::store::VectorStore) over the REST interface of a Qdrant server.
//!
//! ```no_run
//! use agent_framework_qdrant::{QdrantSettings, QdrantStore};
//! use agent_framework_vectors::{Collection, Definition, Field, FieldType};
//!
//! #[derive(serde::Serialize, serde::Deserialize)]
//! struct Note {
//!     id: uuid::Uuid,
//!     topic: String,
//!     vector: Option<Vec<f32>>,
//! }
//!
//! # async fn run() -> agent_framework_types::Result<()> {
//! let store = QdrantStore::connect(&QdrantSettings::new().url("http://localhost:6333"))?;
//! let definition = Definition::new([
//!     Field::key("id", FieldType::Uuid),
//!     Field::data("topic", FieldType::Text).indexed(),
//!     Field::vector("vector", 1536),
//! ])?;
//! let notes: Collection<Note> = Collection::open(&store, "notes", definition)?;
//! notes.ensure_exists().await?;
//! # Ok(())
//! # }
//! ```
//!
//! # What Qdrant does in its own way
//!
//! - A key is a UUID or a whole number that is not negative. A text key must be the text of a UUID.
//! - The default metric is the cosine similarity: a bigger score is better. Qdrant keeps the vectors of this metric with the length 1.
//! - A list has the order of the keys. Another order is an error.
//! - A filter on a text compares whole texts. Qdrant has no `starts_with`, `ends_with` and `contains_text`.
//! - The option `qdrant.payload_index` of a data field chooses its index: `keyword`, `integer`, `float`, `bool`, `datetime` or `uuid`.
//!
//! # Options of one call
//!
//! | Operation | Options |
//! | --- | --- |
//! | `ensure_exists` | `shard_number`, `replication_factor`, `write_consistency_factor`, `on_disk_payload`, `optimizers_config`, `wal_config`, `timeout` |
//! | delete a collection | `timeout` |
//! | upsert, delete | `ordering`, `shard_key_selector`, `timeout` |
//! | get, list | `consistency`, `shard_key_selector`, `timeout` |
//! | search | the same, and `search_params` |

mod client;
mod collection;
mod ensure;
mod filter;
mod options;
mod point;
mod schema;
mod settings;
mod store;

pub use settings::QdrantSettings;
pub use store::QdrantStore;

/// The name in messages.
const STORE: &str = "Qdrant";

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
