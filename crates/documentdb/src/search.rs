//! The pipeline of a vector search.

use std::time::Duration;

use agent_framework_mongodb::driver::vector_to_bson;
use agent_framework_types::{JsonMap, Result};
use agent_framework_vectors::store::{RawSearch, SearchMode};
use agent_framework_vectors::{Definition, VectorField, read_options};
use serde::Deserialize;
use serde_json::json;

use crate::index::{Algorithm, VectorIndex};
use crate::mongodb::bson::{Document, doc};
use crate::schema::SCORE;
use crate::{STORE, filter, limited, record, unsupported, wrong};

/// The options of one search. `null` is the same as no option.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchOptions {
    k: Option<i64>,
    n_probes: Option<i64>,
    ef_search: Option<i64>,
    l_search: Option<i64>,
    max_time_ms: Option<i64>,
}

/// What a search sends, and what the program learns about it.
pub(crate) struct Prepared {
    pub(crate) stages: Vec<Document>,
    pub(crate) limit: Option<Duration>,
    pub(crate) metadata: JsonMap,
}

/// A number of records for the service.
pub(crate) fn count(number: usize) -> Result<i64> {
    i64::try_from(number).or_else(|_| wrong("skip and top must fit in 64 bits with a sign."))
}

/// The limit for the time of an operation.
pub(crate) fn time_limit(milliseconds: Option<i64>) -> Result<Option<i64>> {
    let limit = milliseconds.map(|limit| limited(limit, "max_time_ms", 1, i64::MAX));
    limit.transpose()
}

/// How many near records the index looks at, and how hard it tries.
fn effort(options: &SearchOptions, algorithm: Algorithm, window: i64) -> Result<Document> {
    let k = limited(options.k.unwrap_or(window), "k", window, i64::MAX)?;
    let mut effort = doc! { "k": k };
    let (probes, ef, l) = (options.n_probes, options.ef_search, options.l_search);
    match algorithm {
        Algorithm::Ivf { lists } => {
            if ef.or(l).is_some() {
                return wrong("IVF search supports n_probes, not ef_search or l_search.");
            }
            if let Some(probes) = probes {
                effort.insert("nProbes", limited(probes, "n_probes", 1, lists)?);
            }
        }
        Algorithm::Hnsw { .. } => {
            if probes.or(l).is_some() {
                return wrong("HNSW search supports ef_search, not n_probes or l_search.");
            }
            if let Some(ef) = ef {
                effort.insert("efSearch", limited(ef, "ef_search", 1, i64::MAX)?);
            }
        }
        Algorithm::DiskAnn { .. } => {
            if probes.or(ef).is_some() {
                return wrong("DiskANN search supports l_search, not n_probes or ef_search.");
            }
            let l = limited(l.unwrap_or(k.max(40)), "l_search", 10, 1000)?;
            if k > l {
                return wrong("DiskANN search requires k to be less than or equal to l_search.");
            }
            effort.insert("lSearch", l);
        }
    }
    Ok(effort)
}

/// Checks a search and makes its pipeline.
pub(crate) fn prepare(
    request: &RawSearch,
    options: &JsonMap,
    definition: &Definition,
    indexes: &[VectorIndex],
) -> Result<Prepared> {
    let options: SearchOptions = read_options(options)?;
    if request.mode != SearchMode::Vector || request.keyword_field.is_some() {
        return unsupported("Azure DocumentDB supports dense vector search only.");
    }
    let place = request
        .vector_field(definition)
        .and_then(|(field, settings)| {
            let mut indexes = indexes.iter();
            let index = indexes.find(|index| index.path == field.storage_name())?;
            Some((index, settings))
        });
    let Some((index, settings)) = place else {
        return wrong("Select a vector field from the Azure DocumentDB collection definition.");
    };
    let Some(vector) = &request.vector else {
        return unsupported(
            "Azure DocumentDB search requires a vector, or a collection with an embedding client.",
        );
    };
    let (skip, top) = (count(request.skip)?, count(request.top)?);
    let Some(window) = skip.checked_add(top) else {
        return wrong("skip + top must fit in 64 bits with a sign.");
    };
    let limit = time_limit(options.max_time_ms)?;
    let effort = effort(&options, index.algorithm, window)?;
    let k = effort.get_i64("k").unwrap_or(window);
    let mut search = doc! { "path": &index.path, "vector": vector_to_bson(STORE, vector)? };
    search.extend(effort);
    if let Some(filter) = &request.filter {
        search.insert("filter", filter::translate(filter)?);
    }
    let is_distance = index.similarity == "L2";
    let mut stages = vec![
        doc! { "$search": { "cosmosSearch": search } },
        doc! { "$project": record::projection(definition, request.include_vectors, true) },
    ];
    if let Some(threshold) = request.score_threshold {
        if !threshold.is_finite() {
            return wrong("Azure DocumentDB score_threshold must be a finite number.");
        }
        let operator = if is_distance { "$lte" } else { "$gte" };
        stages.push(doc! { "$match": { SCORE: { operator: threshold } } });
    }
    if skip > 0 {
        stages.push(doc! { "$skip": skip });
    }
    stages.push(doc! { "$limit": top });
    Ok(Prepared {
        stages,
        limit: limit.map(|limit| Duration::from_millis(limit.unsigned_abs())),
        metadata: metadata(index, settings, k),
    })
}

fn metadata(index: &VectorIndex, settings: &VectorField, k: i64) -> JsonMap {
    let direction = if index.similarity == "L2" {
        "maximum"
    } else {
        "minimum"
    };
    let metadata = [
        ("candidate_window", json!(k)),
        ("distance_function", json!(settings.metric.as_str())),
        ("index_kind", json!(settings.index.as_str())),
        ("metric", json!(index.similarity)),
        ("score_threshold_direction", json!(direction)),
    ];
    let metadata = metadata.map(|(name, value)| (name.to_owned(), value));
    JsonMap::from_iter(metadata)
}
