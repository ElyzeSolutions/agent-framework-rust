//! The pipeline of a vector search.

use agent_framework_types::{JsonMap, Result};
use agent_framework_vectors::store::{
    NumberRange, RawSearch, SearchMode, SearchResult, StoredRecord,
};
use agent_framework_vectors::{Definition, read_options};
use mongodb::bson::{Bson, Document, doc};
use serde::Deserialize;
use serde_json::Value;

use crate::driver::{MongoError, plain_bson};
use crate::schema::{SCORE, VectorPlace};
use crate::{STORE, prefilter, record, unsupported, wrong};

/// The service takes no more, and the search can only find so many.
const MOST_CANDIDATES: i64 = 10_000;

/// The options of one search. `null` is the same as no option.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchOptions {
    exact: Option<bool>,
    num_candidates: Option<i64>,
}

/// How many near records the index looks at. `None`: all of them.
fn candidates(options: &SearchOptions, window: i64) -> Result<Option<i64>> {
    if options.exact.unwrap_or_default() {
        if options.num_candidates.is_some() {
            return wrong("num_candidates cannot be supplied when exact=true.");
        }
        return Ok(None);
    }
    if window > MOST_CANDIDATES {
        return wrong(
            "MongoDB ANN search requires skip + top to be at most 10000; use exact=true for a larger window.",
        );
    }
    let Some(count) = options.num_candidates else {
        return Ok(Some((20 * window).min(MOST_CANDIDATES)));
    };
    if !(1..=MOST_CANDIDATES).contains(&count) {
        return wrong("num_candidates must be between 1 and 10000.");
    }
    if count < window {
        return wrong("num_candidates must be greater than or equal to skip + top.");
    }
    Ok(Some(count))
}

/// A number of records for the server.
pub(crate) fn count(number: usize) -> Result<i64> {
    i64::try_from(number).or_else(|_| wrong("skip and top must fit in 64 bits with a sign."))
}

/// Checks a search and makes its pipeline.
pub(crate) fn pipeline(
    request: &RawSearch,
    options: &JsonMap,
    definition: &Definition,
    places: &[VectorPlace],
) -> Result<Vec<Document>> {
    let options: SearchOptions = read_options(options)?;
    if request.mode != SearchMode::Vector || request.keyword_field.is_some() {
        return unsupported("MongoDB keyword-hybrid search is not supported by this store.");
    }
    let field = request.vector_field(definition);
    let place = field.and_then(|(field, _)| {
        let mut places = places.iter();
        places.find(|place| place.name == field.storage_name())
    });
    let Some(place) = place else {
        return wrong("Select a vector field from the MongoDB collection definition.");
    };
    let Some(vector) = &request.vector else {
        return unsupported(
            "MongoDB has no configured server-side vectorization. Give a vector, or give the collection an embedding client.",
        );
    };
    let (skip, top) = (count(request.skip)?, count(request.top)?);
    let Some(window) = skip.checked_add(top) else {
        return wrong("skip + top must fit in 64 bits with a sign.");
    };
    let candidates = candidates(&options, window)?;
    if let Some(threshold) = request.score_threshold
        && !(0.0..=1.0).contains(&threshold)
    {
        return wrong("MongoDB score_threshold must be a finite number between 0 and 1.");
    }
    let mut search = doc! {
        "index": &place.index,
        "path": &place.name,
        "queryVector": numbers(vector)?,
        "limit": window,
    };
    match candidates {
        Some(count) => search.insert("numCandidates", count),
        None => search.insert("exact", true),
    };
    if let Some(filter) = &request.filter {
        search.insert("filter", prefilter::translate(filter)?);
    }
    let mut stages = vec![
        doc! { "$vectorSearch": search },
        doc! { "$set": { SCORE: { "$meta": "vectorSearchScore" } } },
    ];
    if let Some(threshold) = request.score_threshold {
        stages.push(doc! { "$match": { SCORE: { "$gte": threshold } } });
    }
    if skip > 0 {
        stages.push(doc! { "$skip": skip });
    }
    stages.push(doc! { "$limit": top });
    let hidden = record::projection(definition, request.include_vectors);
    if !hidden.is_empty() {
        stages.push(doc! { "$project": hidden });
    }
    Ok(stages)
}

/// The numbers of a vector, all as floats.
pub(crate) fn numbers(vector: &agent_framework_vectors::Vector) -> Result<Bson> {
    let all = NumberRange {
        smallest: f64::MIN,
        biggest: f64::MAX,
        is_whole: false,
    };
    match all.encode(vector, STORE)? {
        Value::Array(numbers) => {
            let numbers = numbers.iter().filter_map(Value::as_f64);
            Ok(Bson::Array(numbers.map(Bson::Double).collect()))
        }
        other => plain_bson(&other),
    }
}

/// Reads one match.
pub(crate) fn result(
    mut document: Document,
    definition: &Definition,
    vectors: bool,
) -> Result<SearchResult<StoredRecord>> {
    let score = match document.remove(SCORE) {
        Some(Bson::Double(score)) => Some(score),
        Some(Bson::Int32(score)) => Some(f64::from(score)),
        _ => None,
    };
    let Some(score) = score.filter(|score| score.is_finite()) else {
        return Err(MongoError::invalid(STORE, "has a match without a finite score").into());
    };
    let record = record::decode(document, definition, vectors)?;
    Ok(SearchResult::new(record, score))
}
