//! The query of a vector search.

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_vectors::store::{RawSearch, SearchMode, SearchResult, SearchResults};
use agent_framework_vectors::{Definition, read_options};
use serde::Deserialize;
use serde_json::{Value, json};

use super::filter::{Parameters, translate};
use super::names::{access, projection};
use super::schema::{Distance, Index, Schema, VectorPlace};
use super::{STORE, invalid, record, unsupported, wrong};
use crate::{Answer, Query, RowOrder, Rows, Scope};

/// The options of one search. `null` is the same as no option.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchOptions {
    search_list_size_multiplier: Option<u32>,
    quantized_vector_list_multiplier: Option<u32>,
    filter_priority: Option<f64>,
    brute_force: Option<bool>,
}

impl SearchOptions {
    /// The arguments of the function after the vector.
    fn arguments(self, place: &VectorPlace, parameters: &mut Parameters) -> Result<String> {
        let mut native = JsonMap::new();
        for (name, native_name, value) in [
            (
                "search_list_size_multiplier",
                "searchListSizeMultiplier",
                self.search_list_size_multiplier,
            ),
            (
                "quantized_vector_list_multiplier",
                "quantizedVectorListMultiplier",
                self.quantized_vector_list_multiplier,
            ),
        ] {
            let Some(value) = value else {
                continue;
            };
            if value == 0 {
                return wrong(format!("{name} must be a positive integer."));
            }
            if place.index == Index::Flat {
                return wrong(format!("{name} is not supported by a flat vector index."));
            }
            if name == "search_list_size_multiplier" && place.index != Index::DiskAnn {
                return wrong(format!("{name} requires a diskANN vector index."));
            }
            native.insert(native_name.to_owned(), json!(value));
        }
        if let Some(priority) = self.filter_priority {
            if !(0.0..=1.0).contains(&priority) {
                return wrong("filter_priority must be a finite number between 0 and 1.");
            }
            if place.index != Index::DiskAnn {
                return wrong("filter_priority requires a diskANN vector index.");
            }
            native.insert("filterPriority".to_owned(), json!(priority));
        }
        let brute_force = self.brute_force.unwrap_or_default();
        if native.is_empty() && !brute_force {
            return Ok(String::new());
        }
        let brute_force = parameters.add("brute_force", brute_force);
        let options = parameters.add("vector_options", native);
        Ok(format!(", {brute_force}, {options}"))
    }
}

/// Checks a search and makes its query.
pub(super) fn query(
    request: &RawSearch,
    options: &JsonMap,
    definition: &Definition,
    schema: &Schema,
) -> Result<(Query, Distance)> {
    let options: SearchOptions = read_options(options)?;
    if request.mode != SearchMode::Vector {
        return unsupported("The Cosmos store supports vector search only.");
    }
    if request.keyword_field.is_some() {
        return wrong("A keyword field is only supported for keyword-hybrid search.");
    }
    let place = request
        .vector_field(definition)
        .and_then(|(field, _)| schema.vector(field.storage_name()));
    let Some(place) = place else {
        return wrong("Cosmos vector search requires a configured vector field.");
    };
    let Some(vector) = &request.vector else {
        return unsupported(
            "The Cosmos store does not support server-side embedding generation. Give the collection an embedding client.",
        );
    };
    if request.score_threshold.is_some() && place.distance == Distance::Euclidean {
        return unsupported(
            "Euclidean score_threshold is not supported because direct Cosmos VectorDistance predicates do not reliably enforce Euclidean cutoffs. Omit score_threshold to use Euclidean search.",
        );
    }
    let mut parameters = Parameters::default();
    // The same vector stands at up to three places of the text.
    parameters
        .0
        .push(("@vector".to_owned(), place.range.encode(vector, STORE)?));
    let arguments = options.arguments(place, &mut parameters)?;
    let distance = format!(
        "VectorDistance({}, @vector{arguments})",
        access(&place.name)?
    );
    let mut conditions = Vec::new();
    if let Some(filter) = &request.filter {
        // Its values start to count at zero, as in a list.
        let mut own = Parameters::default();
        conditions.push(translate(filter, &mut own)?);
        parameters.0.extend(own.0);
    }
    if let Some(threshold) = request.score_threshold {
        if !threshold.is_finite() {
            return wrong("score_threshold must be a finite number.");
        }
        let name = parameters.add("threshold", threshold);
        conditions.push(format!("{distance} >= {name}"));
    }
    let names = definition
        .fields()
        .iter()
        .filter(|field| request.include_vectors || field.as_vector().is_none())
        .map(agent_framework_vectors::Field::storage_name);
    let filter = match conditions.as_slice() {
        [] => String::new(),
        [one] => format!(" WHERE {one}"),
        all => format!(" WHERE ({})", all.join(" AND ")),
    };
    let text = format!(
        "SELECT TOP @top VALUE {{\"record\": {}, \"score\": {distance}}} FROM c{filter} ORDER BY {distance}",
        projection(names)?
    );
    let mut query = Query::new(text, Scope::All);
    query.parameters.extend(
        parameters
            .0
            .into_iter()
            .map(|(name, value)| (name.into(), value)),
    );
    query.rows = Some(Rows {
        // The service has no OFFSET for a search of vectors that reads only a part of the index.
        skip: None,
        top: count(request.top.saturating_add(request.skip)),
        order: Some(RowOrder {
            field: "score".to_owned(),
            is_descending: place.distance != Distance::Euclidean,
        }),
    });
    Ok((query, place.distance))
}

pub(super) fn count(number: usize) -> u64 {
    u64::try_from(number).unwrap_or(u64::MAX)
}

/// Reads the answer to a search.
pub(super) fn results(
    answer: Answer,
    distance: Distance,
    request: &RawSearch,
    definition: &Definition,
) -> Result<SearchResults<agent_framework_vectors::store::StoredRecord>> {
    let Some(charge) = answer.request_charge else {
        return Err(invalid(
            "Cosmos query returned an invalid request-charge header.",
        ));
    };
    // A record without a vector has no score, so it is not a match.
    let has_score = |row: &Value| row.as_object().is_none_or(|row| row.contains_key("score"));
    let rows = answer.results.into_iter().filter(has_score);
    let rows = rows.skip(request.skip);
    let results = rows.map(|mut row| {
        let score = row.get("score").and_then(Value::as_f64);
        let score = score
            .ok_or_else(|| invalid("Cosmos vector search returned a missing or invalid score."))?;
        let found = row.get_mut("record").map(Value::take);
        let found = found.filter(Value::is_object).ok_or_else(|| {
            invalid("Cosmos vector search returned an invalid record projection.")
        })?;
        let record = record::decode(found, definition, request.include_vectors)?;
        Ok(SearchResult::new(record, score))
    });
    let results = SearchResults::new(results.collect::<Result<_>>()?);
    let (kind, direction) = match distance {
        Distance::Euclidean => ("euclidean_distance", "lower_is_better"),
        Distance::Cosine => ("cosine_similarity", "higher_is_better"),
        Distance::DotProduct => ("dotproduct_similarity", "higher_is_better"),
    };
    let metadata = [
        ("score_kind", json!(kind)),
        ("score_direction", json!(direction)),
        ("request_charge", json!(charge)),
        ("activity_id", json!(answer.activity_id)),
        // The client has read all pages.
        ("has_more_results", json!(false)),
    ];
    let metadata = metadata.map(|(name, value)| (name.to_owned(), value));
    Ok(results.with_metadata(JsonMap::from_iter(metadata)))
}
