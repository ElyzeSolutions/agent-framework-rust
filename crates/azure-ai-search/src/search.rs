//! The request of a search.

use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::store::{RawSearch, SearchMode};
use agent_framework_vectors::{Definition, Field, read_options};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::connection::SearchConnection;
use crate::field::Number;
use crate::filter::translate;
use crate::index::Schema;
use crate::version::Preview;

/// The service gives no results after this place.
const WINDOW: usize = 10_000;

#[derive(Deserialize)]
enum FilterMode {
    #[serde(rename = "preFilter")]
    Pre,
    #[serde(rename = "postFilter")]
    Post,
    #[serde(rename = "strictPostFilter")]
    StrictPost,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum QueryType {
    Simple,
    Full,
    Semantic,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum WordMode {
    Any,
    All,
}

/// How good a vector must be, before the service joins it with the words.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, tag = "kind", rename_all = "camelCase")]
enum Threshold {
    SearchScore { value: f64 },
    VectorSimilarity { value: f64 },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Hybrid {
    max_text_recall_size: Option<u32>,
    count_and_facet_mode: Option<String>,
}

/// The options of one search.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SearchOptions {
    exhaustive: Option<bool>,
    weight: Option<f64>,
    oversampling: Option<f64>,
    k_nearest_neighbors: Option<usize>,
    vector_filter_mode: Option<FilterMode>,
    vector_threshold: Option<Threshold>,
    hybrid_search: Option<Hybrid>,
    query_type: Option<QueryType>,
    semantic_configuration_name: Option<String>,
    search_mode: Option<WordMode>,
}

fn wrong<T>(text: impl Into<String>) -> Result<T> {
    Err(Error::new(ErrorKind::InvalidValue, text))
}

impl SearchOptions {
    pub(crate) fn read(options: &JsonMap) -> Result<Self> {
        read_options(options)
    }

    /// The nearest vectors that the service looks at. A page can be only as long as this list.
    fn neighbors(&self, request: &RawSearch) -> Result<usize> {
        let window = request.top.saturating_add(request.skip);
        if window > WINDOW {
            return wrong(format!(
                "The result window of an Azure AI Search vector search cannot exceed {WINDOW}."
            ));
        }
        let smallest = window.max(1);
        let neighbors = self.k_nearest_neighbors.unwrap_or(smallest);
        if !(smallest..=WINDOW).contains(&neighbors) {
            return wrong(format!(
                "k_nearest_neighbors must be between max(1, top + skip) and {WINDOW}."
            ));
        }
        Ok(neighbors)
    }

    /// The part of the request about the vector, without the vector.
    fn vector_query(&self, neighbors: usize, threshold: Option<Value>) -> Result<JsonMap> {
        let mut query = JsonMap::from_iter([("k".to_owned(), json!(neighbors))]);
        if let Some(exhaustive) = self.exhaustive {
            query.insert("exhaustive".to_owned(), json!(exhaustive));
        }
        if let Some(weight) = self.weight {
            if !weight.is_finite() || weight <= 0.0 {
                return wrong("Invalid Azure AI Search weight: it must be greater than 0.");
            }
            query.insert("weight".to_owned(), json!(weight));
        }
        if let Some(oversampling) = self.oversampling {
            if !oversampling.is_finite() || oversampling < 1.0 {
                return wrong("Invalid Azure AI Search oversampling: it must be 1 or more.");
            }
            query.insert("oversampling".to_owned(), json!(oversampling));
        }
        if let Some(threshold) = threshold {
            query.insert("threshold".to_owned(), threshold);
        }
        Ok(query)
    }

    fn threshold(&self, request: &RawSearch) -> Result<Option<Value>> {
        let of = |kind: &str, value: f64| Ok(Some(json!({ "kind": kind, "value": value })));
        match (&self.vector_threshold, request.score_threshold) {
            (Some(_), Some(_)) => wrong("score_threshold and vector_threshold cannot be combined."),
            (None, Some(_))
                if request.mode != SearchMode::Vector
                    || matches!(self.query_type, Some(QueryType::Semantic)) =>
            {
                Err(Error::new(
                    ErrorKind::Unsupported,
                    "score_threshold is only supported for a single pure-vector query.",
                ))
            }
            (None, Some(score)) => of("searchScore", score),
            (Some(Threshold::SearchScore { value }), None) => of("searchScore", *value),
            (Some(Threshold::VectorSimilarity { value }), None) => of("vectorSimilarity", *value),
            (None, None) => Ok(None),
        }
    }

    /// Adds what does not belong to the vector.
    fn apply(self, body: &mut JsonMap) {
        let mut add = |name: &str, value: Value| body.insert(name.to_owned(), value);
        let mode = match self.vector_filter_mode {
            None | Some(FilterMode::Pre) => "preFilter",
            Some(FilterMode::Post) => "postFilter",
            Some(FilterMode::StrictPost) => "strictPostFilter",
        };
        add("vectorFilterMode", json!(mode));
        if let Some(query_type) = self.query_type {
            let query_type = match query_type {
                QueryType::Simple => "simple",
                QueryType::Full => "full",
                QueryType::Semantic => "semantic",
            };
            add("queryType", json!(query_type));
        }
        if let Some(name) = self.semantic_configuration_name {
            add("semanticConfiguration", json!(name));
        }
        if let Some(mode) = self.search_mode {
            let mode = match mode {
                WordMode::Any => "any",
                WordMode::All => "all",
            };
            add("searchMode", json!(mode));
        }
        if let Some(hybrid) = self.hybrid_search {
            let mut settings = JsonMap::new();
            if let Some(size) = hybrid.max_text_recall_size {
                settings.insert("maxTextRecallSize".to_owned(), json!(size));
            }
            if let Some(mode) = hybrid.count_and_facet_mode {
                settings.insert("countAndFacetMode".to_owned(), json!(mode));
            }
            add("hybridSearch", settings.into());
        }
    }
}

/// The fields with the words of a hybrid search.
fn word_fields(request: &RawSearch, definition: &Definition) -> Result<String> {
    if let Some(name) = &request.keyword_field {
        return match definition.field(name) {
            Some(field) if field.is_full_text_indexed() => Ok(field.storage_name().to_owned()),
            _ => wrong("The keyword field must be a full-text-indexed field."),
        };
    }
    let fields = definition
        .data()
        .filter(|field| field.is_full_text_indexed());
    let names: Vec<_> = fields.map(Field::storage_name).collect();
    if names.is_empty() {
        return wrong("Keyword-hybrid search requires a full-text-indexed data field.");
    }
    Ok(names.join(","))
}

/// The body of the request. It checks everything, so that a mistake sends nothing and asks for no token.
pub(crate) fn body(
    request: &RawSearch,
    options: SearchOptions,
    definition: &Definition,
    schema: &Schema,
    connection: &SearchConnection,
) -> Result<JsonMap> {
    let Some((field, _)) = request.vector_field(definition) else {
        return wrong("Azure AI Search requires a configured vector field.");
    };
    let is_hybrid = request.mode == SearchMode::KeywordHybrid;
    let neighbors = options.neighbors(request)?;
    let threshold = options.threshold(request)?;
    let mut previews = Vec::new();
    if threshold.is_some() {
        previews.push(Preview::VectorThreshold);
    }
    if matches!(options.vector_filter_mode, Some(FilterMode::StrictPost)) {
        previews.push(Preview::StrictPostFilter);
    }
    if options.hybrid_search.is_some() {
        if !is_hybrid {
            return wrong("hybrid_search requires a keyword-hybrid search.");
        }
        previews.push(Preview::HybridSearch);
    }
    connection.require(&previews)?;
    let mut query = options.vector_query(neighbors, threshold)?;
    query.insert("fields".to_owned(), json!(field.storage_name()));
    let text = || {
        request.text().ok_or_else(|| {
            Error::new(
                ErrorKind::InvalidType,
                "Azure AI Search needs a text to search for words or to make the vector itself.",
            )
        })
    };
    let (kind, name, value) = match &request.vector {
        // The service takes the numbers of a question as 32 bit floats, for each type of the field.
        Some(vector) => (
            "vector",
            "vector",
            Number::Single.range().encode(vector, crate::STORE)?,
        ),
        None => ("text", "text", json!(text()?)),
    };
    query.insert("kind".to_owned(), json!(kind));
    query.insert(name.to_owned(), value);
    let mut body = JsonMap::from_iter([
        ("vectorQueries".to_owned(), json!([query])),
        ("top".to_owned(), json!(request.top)),
        ("skip".to_owned(), json!(request.skip)),
        (
            "select".to_owned(),
            json!(schema.select(request.include_vectors)?),
        ),
    ]);
    if is_hybrid {
        body.insert("search".to_owned(), json!(text()?));
        body.insert(
            "searchFields".to_owned(),
            json!(word_fields(request, definition)?),
        );
    } else if request.keyword_field.is_some() {
        return wrong("A keyword field is only supported for keyword-hybrid search.");
    }
    if let Some(filter) = &request.filter {
        body.insert("filter".to_owned(), json!(translate(filter, schema)?));
    }
    options.apply(&mut body);
    Ok(body)
}
