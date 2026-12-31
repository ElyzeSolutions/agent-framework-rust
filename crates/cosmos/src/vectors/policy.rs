//! Compares a container that is there with the definition.
//!
//! The store never changes such a container. A wrong policy would make a search slow or wrong without a word, so it is an error.

use std::collections::{BTreeMap, BTreeSet};

use agent_framework_core::types::Result;
use serde_json::{Map, Value, json};

use super::names::normal_path;
use super::schema::Schema;
use super::wrong;

/// The entries of a list in a policy.
fn entries<'a>(policy: &'a Value, name: &str) -> Result<Vec<&'a Map<String, Value>>> {
    let entries = policy.get(name).and_then(Value::as_array);
    let entries = entries.and_then(|entries| entries.iter().map(Value::as_object).collect());
    entries.map_or_else(
        || {
            wrong(format!(
                "Existing Cosmos policy has an invalid '{name}' value."
            ))
        },
        Ok,
    )
}

fn path_of(entry: &Map<String, Value>) -> Result<String> {
    let path = entry.get("path").and_then(normal_path);
    path.map_or_else(|| wrong("Existing Cosmos policy has an invalid path."), Ok)
}

fn paths(policy: &Value, name: &str) -> Result<BTreeSet<String>> {
    entries(policy, name)?.into_iter().map(path_of).collect()
}

/// A word of a policy. The service does not look at its capital letters.
fn word(entry: &Map<String, Value>, name: &str) -> String {
    let word = entry.get(name).and_then(Value::as_str);
    word.unwrap_or_default().to_ascii_lowercase()
}

/// The path, the type, the distance and the length of each vector.
fn embeddings(policy: &Value) -> Result<BTreeSet<(String, String, String, String)>> {
    let entries = entries(policy, "vectorEmbeddings")?.into_iter();
    entries
        .map(|entry| {
            Ok((
                path_of(entry)?,
                word(entry, "dataType"),
                word(entry, "distanceFunction"),
                entry.get("dimensions").unwrap_or(&Value::Null).to_string(),
            ))
        })
        .collect()
}

fn indexes(policy: &Value) -> Result<BTreeMap<String, &Map<String, Value>>> {
    let entries = entries(policy, "vectorIndexes")?.into_iter();
    entries.map(|entry| Ok((path_of(entry)?, entry))).collect()
}

/// Refuses a container that does not fit.
pub(super) fn check(container: &Value, schema: &Schema) -> Result<()> {
    let key = container.get("partitionKey").and_then(Value::as_object);
    let Some(key) = key else {
        return wrong("Existing Cosmos container is missing its partition-key policy.");
    };
    if key.get("paths") != Some(&json!(["/id"])) || word(key, "kind") != "hash" {
        return wrong(
            "Existing Cosmos container must use the single Hash partition key path '/id'.",
        );
    }
    let Some(policy) = container
        .get("vectorEmbeddingPolicy")
        .filter(|it| it.is_object())
    else {
        return wrong("Existing Cosmos container has no vector embedding policy.");
    };
    if embeddings(policy)? != embeddings(&schema.vector_policy)? {
        return wrong(
            "Existing Cosmos vector embedding policy is incompatible with the collection definition.",
        );
    }
    let policy = container.get("indexingPolicy").and_then(Value::as_object);
    let Some(settings) = policy else {
        return wrong("Existing Cosmos container has no indexing policy.");
    };
    let is_consistent =
        !settings.contains_key("indexingMode") || word(settings, "indexingMode") == "consistent";
    let is_automatic = settings
        .get("automatic")
        .is_none_or(|value| *value == json!(true));
    if !is_consistent || !is_automatic {
        return wrong("Existing Cosmos container must use automatic consistent indexing.");
    }
    let policy = container.get("indexingPolicy").unwrap_or(&Value::Null);
    if !paths(policy, "includedPaths")?.contains("/*") {
        return wrong("Existing Cosmos indexing policy must include the root path '/*'.");
    }
    let excluded = paths(policy, "excludedPaths")?;
    if !paths(&schema.indexing_policy, "excludedPaths")?.is_subset(&excluded) {
        return wrong(
            "Existing Cosmos indexing policy does not exclude all required vector paths.",
        );
    }
    if !excluded.is_disjoint(&schema.indexed_paths) {
        return wrong(
            "Existing Cosmos indexing policy excludes a data field that must remain indexed.",
        );
    }
    let (actual, expected) = (indexes(policy)?, indexes(&schema.indexing_policy)?);
    if !actual.keys().eq(expected.keys()) {
        return wrong(
            "Existing Cosmos vector index paths are incompatible with the collection definition.",
        );
    }
    let pairs = expected
        .iter()
        .filter_map(|(path, index)| Some((path, index, actual.get(path)?)));
    for (path, expected, actual) in pairs {
        if word(actual, "type") != word(expected, "type") {
            return wrong(format!(
                "Existing Cosmos vector index type for '{path}' is incompatible."
            ));
        }
        for option in [
            "quantizerType",
            "quantizationByteSize",
            "indexingSearchListSize",
        ] {
            if expected.contains_key(option) && actual.get(option) != expected.get(option) {
                return wrong(format!(
                    "Existing Cosmos vector index option '{option}' for '{path}' is incompatible."
                ));
            }
        }
        // The service writes its default into the policy.
        let quantizer = actual.get("quantizerType").unwrap_or(&Value::Null);
        let is_default = quantizer.is_null() || *quantizer == "product";
        if !expected.contains_key("quantizerType") && !is_default {
            return wrong(format!(
                "Existing Cosmos vector index quantizer for '{path}' is incompatible."
            ));
        }
    }
    Ok(())
}
