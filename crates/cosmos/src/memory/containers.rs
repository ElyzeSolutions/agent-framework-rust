//! The containers of the Python toolkit.

use agent_framework_core::types::JsonMap;
use serde_json::{Value, json};

use crate::ContainerSpec;

pub(super) const TURNS: &str = "memories_turns";
pub(super) const MEMORIES: &str = "memories";
pub(super) const SUMMARIES: &str = "memories_summaries";
pub(super) const COUNTERS: &str = "counter";
const LEASES: &str = "leases";

/// The length of the vectors.
pub(super) const DIMENSIONS: u32 = 1536;
/// Seconds that a turn stays: 30 days.
pub(super) const TURN_TTL: i64 = 2_592_000;

/// Fields that a search by meaning and by words needs.
fn search_policies(dimensions: u32) -> JsonMap {
    let vectors = json!({
        "vectorEmbeddings": [{
            "path": "/embedding",
            "dataType": "float32",
            "distanceFunction": "cosine",
            "dimensions": dimensions,
        }],
    });
    let index = json!({
        "indexingMode": "consistent",
        "automatic": true,
        "includedPaths": [{ "path": "/*" }],
        "excludedPaths": [
            { "path": "/source_memory_ids/*" },
            { "path": "/supersedes_ids/*" },
            { "path": "/\"_etag\"/?" },
        ],
        "vectorIndexes": [{ "path": "/embedding", "type": "quantizedFlat" }],
        "fullTextIndexes": [{ "path": "/content" }],
    });
    let words = json!({
        "defaultLanguage": "en-US",
        "fullTextPaths": [{ "path": "/content", "language": "en-US" }],
    });
    JsonMap::from_iter([
        ("vectorEmbeddingPolicy".to_owned(), vectors),
        ("indexingPolicy".to_owned(), index),
        ("fullTextPolicy".to_owned(), words),
    ])
}

/// All five, as the toolkit creates them.
pub(super) fn all(dimensions: u32) -> [ContainerSpec; 5] {
    let searchable = |name: &str, ttl: i64| {
        let mut spec = ContainerSpec::new(name, &["/user_id", "/thread_id"]);
        spec.default_ttl = Some(ttl);
        spec.properties = search_policies(dimensions);
        spec
    };
    let mut summaries = searchable(SUMMARIES, -1);
    let newest = json!([[
        { "path": "/user_id", "order": "ascending" },
        { "path": "/thread_id", "order": "ascending" },
        { "path": "/version", "order": "descending" },
    ]]);
    let index = summaries.properties.get_mut("indexingPolicy");
    if let Some(index) = index.and_then(Value::as_object_mut) {
        index.insert("compositeIndexes".into(), newest);
    }
    [
        searchable(MEMORIES, -1),
        searchable(TURNS, TURN_TTL),
        summaries,
        ContainerSpec::new(COUNTERS, &["/user_id", "/thread_id"]),
        ContainerSpec::new(LEASES, &["/id"]),
    ]
}
