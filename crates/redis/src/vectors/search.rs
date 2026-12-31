//! Questions to the index.

use agent_framework_types::{JsonMap, Result};
use agent_framework_vectors::store::{ListRequest, Order, RawSearch, SearchMode};
use agent_framework_vectors::{Definition, FieldType};
use redis::{Cmd, Value, cmd};
use serde_json::json;

use super::filter::Query;
use super::record::vector_bytes;
use super::schema::{is_indexed, metric_of};
use super::{invalid, unsupported};
use crate::error::wrong;
use crate::index::{Storage, text};

/// The name of the score in an answer. No field can have it.
const DISTANCE: &str = "_af_distance";

/// Starts a command. The rest comes from [`finish`].
fn start(index: &str, query: &str) -> Cmd {
    let mut command = cmd("FT.SEARCH");
    command.arg(index).arg(query);
    command
}

/// Adds the page and the values.
fn finish(command: &mut Cmd, skip: usize, top: usize, values: &[(String, Vec<u8>)]) {
    command.arg("LIMIT").arg(skip).arg(top);
    if !values.is_empty() {
        command.arg("PARAMS").arg(2 * values.len());
        for (name, value) in values {
            command.arg(name).arg(value);
        }
    }
    command.arg("DIALECT").arg(2);
}

/// The command for a list.
pub(super) fn list(
    index: &str,
    request: &ListRequest,
    definition: &Definition,
    storage: Storage,
) -> Result<Cmd> {
    let query = Query::new(request.filter.as_ref(), storage)?;
    let (field, order) = match request.order_by.as_slice() {
        [] => (definition.key(), Order::Ascending),
        [(field, order)] => (field, *order),
        _ => {
            return unsupported("Redis filtered retrieval supports exactly one order_by field.");
        }
    };
    if !is_indexed(field) || matches!(field.ty(), Some(FieldType::List(_))) {
        return unsupported("Redis ordering requires an indexed scalar field.");
    }
    let mut command = start(index, &query.text);
    command.arg("NOCONTENT");
    command.arg("SORTBY").arg(field.storage_name());
    command.arg(match order {
        Order::Ascending => "ASC",
        Order::Descending => "DESC",
    });
    finish(&mut command, request.skip, request.top, &query.values);
    Ok(command)
}

/// The command for a search, and what the scores mean.
pub(super) fn near(
    index: &str,
    request: &RawSearch,
    definition: &Definition,
    storage: Storage,
) -> Result<(Cmd, JsonMap)> {
    if request.mode != SearchMode::Vector || request.keyword_field.is_some() {
        return unsupported("The Redis store supports dense vector search only.");
    }
    let field = request.vector_field(definition);
    let (Some((field, settings)), Some(vector)) = (field, &request.vector) else {
        return wrong("Redis search requires a vector field and a vector or an embedding client.");
    };
    let name = field.storage_name();
    let Query {
        text: filter,
        mut values,
    } = Query::new(request.filter.as_ref(), storage)?;
    values.push(("vector".to_owned(), vector_bytes(vector, field, settings)?));
    let query = match request.score_threshold {
        None => {
            let count = request.top.saturating_add(request.skip);
            format!("({filter})=>[KNN {count} @{name} $vector AS {DISTANCE}]")
        }
        Some(limit) if !limit.is_finite() => {
            return wrong("Redis score_threshold must be a finite distance.");
        }
        Some(limit) if limit < 0.0 => {
            return unsupported("Redis VECTOR_RANGE requires a non-negative distance threshold.");
        }
        Some(limit) => {
            values.push(("radius".to_owned(), format!("{limit:?}").into_bytes()));
            let near = format!(
                "@{name}:[VECTOR_RANGE $radius $vector]=>{{$yield_distance_as: {DISTANCE}}}"
            );
            match filter.as_str() {
                "*" => near,
                filter => format!("({near} {filter})"),
            }
        }
    };
    let mut command = start(index, &query);
    command.arg("RETURN").arg(1).arg(DISTANCE);
    command.arg("SORTBY").arg(DISTANCE).arg("ASC");
    finish(&mut command, request.skip, request.top, &values);
    let about = json!({
        "distance_metric": metric_of(&settings.metric),
        "score_direction": "lower",
    });
    let about = match about {
        serde_json::Value::Object(about) => about,
        _ => JsonMap::new(),
    };
    Ok((command, about))
}

fn key(value: &Value, prefix: &str) -> Result<String> {
    match text(value) {
        Some(key) if key.starts_with(prefix) => Ok(key.to_owned()),
        Some(_) => invalid("Redis returned a key outside the collection prefix."),
        None => invalid("Redis returned a key that is no text."),
    }
}

/// The keys of an answer to [`list`].
pub(super) fn keys(answer: &[Value], prefix: &str) -> Result<Vec<String>> {
    // The first part is the number of all records that fit.
    let keys = answer.iter().skip(1);
    keys.map(|value| key(value, prefix)).collect()
}

/// The keys and the distances of an answer to [`near`].
pub(super) fn distances(answer: &[Value], prefix: &str) -> Result<Vec<(String, f64)>> {
    let (pairs, rest) = answer.get(1..).unwrap_or_default().as_chunks::<2>();
    if !rest.is_empty() {
        return invalid("Redis returned a key without its distance.");
    }
    let one = |[found, about]: &[Value; 2]| {
        let (about, _) = about.as_sequence().unwrap_or_default().as_chunks::<2>();
        let distance = about.iter().find_map(|[name, value]| {
            let value = text(value).filter(|_| text(name) == Some(DISTANCE));
            value?.parse::<f64>().ok()
        });
        match distance {
            Some(distance) if distance.is_finite() => Ok((key(found, prefix)?, distance)),
            Some(_) => invalid("Redis returned a non-finite vector distance."),
            None => invalid("Redis returned a key without its distance."),
        }
    };
    pairs.iter().map(one).collect()
}
