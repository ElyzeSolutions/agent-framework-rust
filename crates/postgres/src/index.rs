//! The options of a vector field, and the indexes of a table.

use agent_framework_sql::{Column, Statement, Step, Table, short_name};
use agent_framework_types::{Error, ErrorKind, Result};
use agent_framework_vectors::{Element, Field, IndexKind, VectorField};
use serde_json::Value;

use crate::dialect::{operator, quote};

const NEEDS_TRAINING: &str = "IVFFlat requires training data. Create with create_indexes=false, upsert vectors, then call \
     ensure_exists again.";

/// How the server keeps the numbers of a vector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Storage {
    /// 32 bit floats.
    Full,
    /// 16 bit floats.
    Half,
}

impl Storage {
    /// The form of a vector field. Another field has no meaning here.
    pub(crate) fn of(field: &Field) -> Result<Self> {
        let is_half = field
            .as_vector()
            .is_some_and(|vector| vector.element == Element::Float16);
        match field.provider_options().get("postgres.vector_type") {
            None if is_half => Ok(Self::Half),
            None => Ok(Self::Full),
            Some(Value::String(name)) if name == "vector" => Ok(Self::Full),
            Some(Value::String(name)) if name == "halfvec" => Ok(Self::Half),
            Some(_) => Err(Error::new(
                ErrorKind::Unsupported,
                "postgres.vector_type supports only 'vector' and 'halfvec'.",
            )),
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Full => "vector",
            Self::Half => "halfvec",
        }
    }

    /// The most dimensions of an index.
    fn index_limit(self) -> i64 {
        match self {
            Self::Full => 2000,
            Self::Half => 4000,
        }
    }
}

/// The checked numbers for an index. They are the only values that go into the text of a statement: it takes no parameters there.
pub(crate) struct IndexOptions {
    m: i64,
    ef_construction: i64,
    lists: i64,
}

fn number(name: &str, value: &Value, least: i64, most: i64) -> Result<i64> {
    let number = value
        .as_i64()
        .filter(|value| (least..=most).contains(value));
    number.ok_or_else(|| {
        Error::new(
            ErrorKind::InvalidValue,
            format!("{name} must be an integer between {least} and {most}."),
        )
    })
}

impl IndexOptions {
    /// Checks all options of a vector field.
    pub(crate) fn read(field: &Field, vector: &VectorField) -> Result<Self> {
        let options = field.provider_options();
        let storage = Storage::of(field)?;
        let dimensions = Value::from(vector.dimensions);
        number("dimensions", &dimensions, 1, 16_000)?;
        let allowed: &[&str] = match vector.index {
            IndexKind::Hnsw => &["postgres.m", "postgres.ef_construction"],
            IndexKind::IvfFlat => &["postgres.lists"],
            _ => &[],
        };
        let is_known = |name: &str| name == "postgres.vector_type" || allowed.contains(&name);
        let unknown = options.keys().map(String::as_str);
        let unknown: Vec<_> = unknown
            .filter(|name| name.starts_with("postgres.") && !is_known(name))
            .collect();
        if !unknown.is_empty() {
            return Err(Error::new(
                ErrorKind::Unsupported,
                format!(
                    "Unsupported Postgres provider annotation(s): {}.",
                    unknown.join(", ")
                ),
            ));
        }
        let option = |name: &str, default: i64, least: i64, most: i64| match options.get(name) {
            Some(value) => number(name, value, least, most),
            None => number(name, &default.into(), least, most),
        };
        let m = option("postgres.m", 16, 2, 100)?;
        let read = Self {
            m,
            ef_construction: option("postgres.ef_construction", 64, 2 * m, 1000)?,
            lists: option("postgres.lists", 100, 1, 32_768)?,
        };
        if vector.index == IndexKind::IvfFlat && operator(&vector.metric).1 == "l1" {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "IVFFlat does not support Manhattan distance.",
            ));
        }
        if matches!(vector.index, IndexKind::Hnsw | IndexKind::IvfFlat) {
            let most = storage.index_limit();
            number("indexed vector dimensions", &dimensions, 1, most)?;
        }
        Ok(read)
    }
}

/// The steps to the index of a column. Empty when it needs none.
pub(crate) fn steps(schema: &str, table: &Table, column: &Column) -> Result<Vec<Step>> {
    let Column { field, text, .. } = column;
    // The same name as in Python, so that both find an index that is there.
    let name = short_name("af_vector_", &[schema, &table.name, field.storage_name()]);
    let name = quote(&name)?;
    let start = format!("CREATE INDEX IF NOT EXISTS {name} ON {}", table.text);
    let Some(vector) = field.as_vector() else {
        let create = Statement::new(format!("{start} ({text})"));
        return Ok(if field.is_indexed() {
            vec![Step::run(create)]
        } else {
            Vec::new()
        });
    };
    let options = IndexOptions::read(field, vector)?;
    let (_, metric) = operator(&vector.metric);
    let class = format!("\"{}_{metric}_ops\"", Storage::of(field)?.name());
    Ok(match vector.index {
        IndexKind::Hnsw => {
            let IndexOptions {
                m, ef_construction, ..
            } = options;
            vec![Step::run(Statement::new(format!(
                "{start} USING hnsw ({text} {class}) WITH (m = {m}, ef_construction = {ef_construction})"
            )))]
        }
        IndexKind::IvfFlat => {
            let any = format!(
                "SELECT 1 FROM {} WHERE {text} IS NOT NULL LIMIT 1",
                table.text
            );
            let create = format!(
                "{start} USING ivfflat ({text} {class}) WITH (lists = {})",
                options.lists
            );
            vec![
                Step::check(Statement::new(any), NEEDS_TRAINING),
                Step::run(Statement::new(create)),
            ]
        }
        _ => Vec::new(),
    })
}
