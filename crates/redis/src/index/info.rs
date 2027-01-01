//! What the server says about its indexes.

use redis::{Cmd, RedisError, Value, cmd};

use super::{FieldKind, IndexField, Schema, Storage, Tag, VectorIndex};
use crate::RedisConnection;
use crate::error::Failure;

/// An index of the server.
pub(crate) struct Found {
    /// What the keys of its records start with. `None`: it has several beginnings.
    #[cfg(feature = "vectors")]
    pub(crate) prefix: Option<String>,
    /// `None`: this crate does not make such an index.
    pub(crate) schema: Option<Schema>,
}

/// Looks for an index. `None`: there is no index with this name.
pub(crate) async fn read(
    connection: &RedisConnection,
    index: &str,
) -> Result<Option<Found>, Failure> {
    let mut command = cmd("FT.INFO");
    let info: Result<Value, Failure> = connection.ask(command.arg(index)).await;
    match info {
        Ok(info) => Ok(Some(Found {
            #[cfg(feature = "vectors")]
            prefix: prefix_of(&info),
            schema: schema_of(&info),
        })),
        Err(Failure::Redis(error)) if is_missing(&error) => Ok(None),
        Err(failure) => Err(failure),
    }
}

/// True when the server says that there is no such index. Each version has its own words.
fn is_missing(error: &RedisError) -> bool {
    let words = error.to_string().to_lowercase();
    ["unknown index", "no such index"]
        .iter()
        .any(|text| words.contains(text))
        || (words.contains("index") && words.contains("not found"))
}

/// Deletes only the index. Its records stay.
pub(crate) async fn remove(connection: &RedisConnection, index: &str) -> Result<(), Failure> {
    drop_index(connection, index, cmd("FT.DROPINDEX").arg(index)).await
}

pub(super) async fn drop_index(
    connection: &RedisConnection,
    index: &str,
    command: &Cmd,
) -> Result<(), Failure> {
    let answer: Result<Value, Failure> = connection.change(command).await;
    match answer {
        Ok(_) => Ok(()),
        // Somebody else was faster, or the server did it and its answer got lost. An index that is there can be a new one.
        Err(failure) => match read(connection, index).await? {
            None => Ok(()),
            Some(_) => Err(failure),
        },
    }
}

fn prefix_of(info: &Value) -> Option<String> {
    match named(named(info, "index_definition")?, "prefixes")?.as_sequence()? {
        [prefix] => Some(text(prefix)?.to_owned()),
        _ => None,
    }
}

/// They change what a query finds, and this crate does not use them.
const OTHER_FLAGS: [&str; 4] = ["NOINDEX", "NOSTEM", "PHONETIC", "WITHSUFFIXTRIE"];

fn schema_of(info: &Value) -> Option<Schema> {
    let about = named(info, "index_definition")?;
    let storage = match text(named(about, "key_type")?)? {
        "HASH" => Storage::Hash,
        "JSON" => Storage::Json,
        _ => return None,
    };
    let fields = named(info, "attributes")?.as_sequence()?;
    let schema = Schema {
        storage,
        prefix: prefix_of(info)?,
        fields: fields.iter().map(field_of).collect::<Option<_>>()?,
    };
    Some(schema.sorted())
}

fn field_of(field: &Value) -> Option<IndexField> {
    // A program can give a field the name `type`, so the first names are found by their places.
    let [_, path, _, name, _, kind, about @ ..] = field.as_sequence()? else {
        return None;
    };
    let has = |flag| about.iter().any(|part| text(part) == Some(flag));
    let part = |name| {
        let place = about.iter().position(|part| text(part) == Some(name))?;
        about.get(place + 1)
    };
    if OTHER_FLAGS.into_iter().any(has) {
        return None;
    }
    let kind = match text(kind)? {
        "TAG" => FieldKind::Tag(Tag {
            separator: text(part("SEPARATOR")?)?.to_owned(),
            is_exact: has("CASESENSITIVE"),
            finds_nothing: has("INDEXMISSING") && has("INDEXEMPTY"),
            is_sortable: has("SORTABLE"),
        }),
        "TEXT"
            if part("WEIGHT")
                .and_then(text)
                .is_none_or(|weight| weight == "1") =>
        {
            FieldKind::Text
        }
        "NUMERIC" if has("INDEXMISSING") && has("SORTABLE") => FieldKind::Number,
        "VECTOR" => {
            let one_of = |name, known: &[&'static str]| {
                let found = text(part(name)?)?;
                known.iter().copied().find(|known| found == *known)
            };
            FieldKind::Vector(VectorIndex {
                algorithm: one_of("algorithm", &["FLAT", "HNSW"])?,
                element: one_of("data_type", &["FLOAT32", "FLOAT64", "FLOAT16", "BFLOAT16"])?,
                dimensions: number(part("dim")?)?,
                metric: one_of("distance_metric", &["COSINE", "L2", "IP"])?,
            })
        }
        _ => return None,
    };
    Some(IndexField {
        name: text(name)?.to_owned(),
        path: text(path)?.to_owned(),
        kind,
    })
}

/// The value after a name in a flat list of names and values.
fn named<'a>(list: &'a Value, name: &str) -> Option<&'a Value> {
    let list = list.as_sequence()?;
    let (pairs, _) = list.as_chunks::<2>();
    let mut pairs = pairs.iter();
    pairs.find_map(|[known, value]| (text(known) == Some(name)).then_some(value))
}

pub(crate) fn text(value: &Value) -> Option<&str> {
    match value {
        Value::BulkString(bytes) => std::str::from_utf8(bytes).ok(),
        Value::SimpleString(text) => Some(text),
        _ => None,
    }
}

fn number(value: &Value) -> Option<usize> {
    match value {
        Value::Int(number) => usize::try_from(*number).ok(),
        value => text(value)?.parse().ok(),
    }
}
