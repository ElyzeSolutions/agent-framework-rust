//! Azure AI Search for Agent Framework for Rust: a vector store, and providers that give the model what the service knows.
//!
//! - [`AzureSearchStore`] is the store.
//! - [`AzureSearchContext`] searches one index before each run.
//! - [`KnowledgeBaseContext`] asks a knowledge base before each run. The service plans the search itself.
//!
//! [`AzureSearchStore`] implements [`VectorStore`](agent_framework_vectors::store::VectorStore) over the REST interface of the service.
//!
//! ```no_run
//! use agent_framework_azure_ai_search::{AzureSearchSettings, AzureSearchStore, SearchConnection};
//! use agent_framework_vectors::{Collection, Definition, Field, FieldType, Search};
//!
//! #[derive(serde::Serialize, serde::Deserialize)]
//! struct Hotel {
//!     id: String,
//!     description: String,
//!     vector: Option<Vec<f32>>,
//! }
//!
//! # async fn run(vector: Vec<f32>) -> agent_framework_types::Result<()> {
//! let settings = AzureSearchSettings::from_environment()?;
//! let store = AzureSearchStore::new(SearchConnection::with_key(&settings)?);
//! let definition = Definition::new([
//!     Field::key("id", FieldType::Text),
//!     Field::data("description", FieldType::Text).full_text_indexed(),
//!     Field::vector("vector", 1536),
//! ])?;
//! let hotels: Collection<Hotel> = Collection::open(&store, "hotels", definition)?;
//! hotels.ensure_exists().await?;
//! let found = hotels.search(Search::text("near the sea").with_vector(vector).hybrid()).await?;
//! # Ok(())
//! # }
//! ```
//!
//! # What this service does in its own way
//!
//! - A written document can be seen a moment later, not at once.
//! - A key has only ASCII letters, digits, `-`, `_` and `=`, and does not start with `_`.
//! - The score is one of the service. It is not the value of the metric, but a bigger one is better. The score of a hybrid search comes
//!   from the ranks. The metadata of the results say which one it is: `score_kind` is `search_score` or `rrf`.
//! - A missing field and null are the same. So the filters `ne`, `exists`, `is_null` and `is_not_null` are errors.
//! - Words are found with a hybrid search or with the filter operator `azure_ai_search.match`, not with `contains_text`.
//! - A list can have an order only of fields that are sortable. Null comes first in an ascending order.
//! - `ensure_exists` never changes an index that is there.
//!
//! # Options of a field
//!
//! They are an object in the option `azure_ai_search`: `type` (a type name of the service such as `Edm.Int32`), `sortable`, `facetable`,
//! `analyzer_name`, `search_analyzer_name`, `index_analyzer_name`, `synonym_map_names`, `vector_search_profile_name`, `stored`,
//! `retrievable`. With a preview version also `permission_filter`, `sensitivity_label_id`, `sensitivity_label_name`, `source_document_id`
//! and `sharepoint_site_url`. [`IndexOptions`] has what belongs to the whole index.
//!
//! # Options of one search
//!
//! `exhaustive`, `weight`, `oversampling`, `k_nearest_neighbors`, `vector_filter_mode`, `query_type`, `semantic_configuration_name`,
//! `search_mode`. With a preview version also a score threshold, `vector_threshold` (`{"kind": "vectorSimilarity", "value": 0.8}`),
//! `hybrid_search` (`{"max_text_recall_size": 200}`) and the filter mode `strictPostFilter`. Listing the collections has the preview
//! options `search`, `search_type` and `page_size`.

mod collection;
mod connection;
mod context;
mod documents;
mod field;
mod filter;
mod index;
mod search;
mod settings;
mod store;
mod version;

pub use connection::{SEARCH_SCOPE, SearchConnection};
pub use context::{
    AzureSearchContext, AzureSearchContextBuilder, KnowledgeBaseContext,
    KnowledgeBaseContextBuilder, KnowledgeModel, KnowledgeOutput, KnowledgeSource, RetrievalEffort,
};
pub use index::IndexOptions;
pub use settings::AzureSearchSettings;
pub use store::AzureSearchStore;
pub use version::ApiVersion;

/// The name in messages.
const STORE: &str = "Azure AI Search";

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
