//! The text of statements for `PostgreSQL`.

use agent_framework_sql::{
    Column, Dialect, Scored, SearchPlan, Slot, SqlValue, Statement, Step, Table, needs_type,
};
use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::store::Capabilities;
use agent_framework_vectors::{
    Definition, Element, Field, FieldType, IndexKind, Metric, Vector, VectorField, read_options,
};
use serde_json::Value;

use crate::index::{IndexOptions, Storage};
use crate::search;

const NAME: &str = "PostgreSQL";
/// The biggest number that a `halfvec` can round to a finite one.
const HALF_LIMIT: f32 = 65_520.0;

/// One schema of a database.
pub(crate) struct Postgres {
    schema: String,
}

impl Postgres {
    pub(crate) fn new(schema: String) -> Result<Self> {
        quote(&schema)?;
        Ok(Self { schema })
    }
}

/// Quotes a name. The server cuts a longer name without an error, so two tables could be the same one.
pub(crate) fn quote(name: &str) -> Result<String> {
    if name.is_empty() || name.len() > 63 || name.contains('\0') {
        return Err(Error::new(
            ErrorKind::InvalidValue,
            "Postgres identifiers must contain 1-63 UTF-8 bytes and no NUL.",
        ));
    }
    Ok(format!("\"{}\"", name.replace('"', "\"\"")))
}

/// The operator of `pgvector` and the name of its operators for an index. A smaller result is always better.
pub(crate) fn operator(metric: &Metric) -> (&'static str, &'static str) {
    match metric {
        Metric::DotProduct | Metric::NegativeDotProduct => ("<#>", "ip"),
        Metric::EuclideanDistance => ("<->", "l2"),
        Metric::Manhattan => ("<+>", "l1"),
        // The capabilities let no other metric come here.
        _ => ("<=>", "cosine"),
    }
}

fn column_type(ty: &FieldType) -> Option<&'static str> {
    Some(match ty {
        FieldType::Text => "text COLLATE \"C\"",
        FieldType::Integer => "bigint",
        FieldType::Float => "double precision",
        FieldType::Bool => "boolean",
        FieldType::Uuid => "uuid",
        FieldType::Bytes => "bytea",
        FieldType::Date => "date",
        FieldType::DateTime => "timestamp with time zone",
        FieldType::List(_) | FieldType::Json => "jsonb",
        _ => return None,
    })
}

/// The type of a parameter. The server then never guesses it, and the driver knows which bytes to send.
fn cast(slot: Slot<'_>) -> &'static str {
    let field = match slot {
        Slot::Field(field) => field,
        Slot::Json => return "::jsonb",
        Slot::Integer => return "::int8",
        Slot::Float => return "::float8",
        _ => return "::text",
    };
    if field.as_vector().is_some() {
        return match Storage::of(field) {
            Ok(Storage::Half) => "::vector::halfvec",
            _ => "::vector",
        };
    }
    match field.ty() {
        Some(FieldType::Text) => "::text",
        Some(FieldType::Integer) => "::int8",
        Some(FieldType::Float) => "::float8",
        Some(FieldType::Bool) => "::bool",
        Some(FieldType::Uuid) => "::uuid",
        Some(FieldType::Bytes) => "::bytea",
        Some(FieldType::Date) => "::date",
        Some(FieldType::DateTime) => "::timestamptz",
        _ => "::jsonb",
    }
}

fn has_nul(value: &Value) -> bool {
    match value {
        Value::String(text) => text.contains('\0'),
        Value::Array(items) => items.iter().any(has_nul),
        Value::Object(items) => items
            .iter()
            .any(|(name, value)| name.contains('\0') || has_nul(value)),
        _ => false,
    }
}

fn is_json(ty: &FieldType) -> bool {
    matches!(ty, FieldType::List(_) | FieldType::Json)
}

impl Dialect for Postgres {
    fn name(&self) -> &'static str {
        NAME
    }

    fn capabilities(&self) -> Capabilities {
        let keys = [FieldType::Text, FieldType::Integer, FieldType::Uuid];
        Capabilities::new(NAME)
            .key_types(keys.clone())
            .auto_key_types(keys)
            .elements([Element::Float32, Element::Float16])
            .index_kinds([
                IndexKind::Default,
                IndexKind::Flat,
                IndexKind::Hnsw,
                IndexKind::IvfFlat,
            ])
            .metrics([
                Metric::Default,
                Metric::CosineDistance,
                Metric::CosineSimilarity,
                Metric::DotProduct,
                Metric::NegativeDotProduct,
                Metric::EuclideanDistance,
                Metric::Manhattan,
            ])
    }

    fn check(&self, definition: &Definition) -> Result<()> {
        for field in definition.fields() {
            if field.is_full_text_indexed() {
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    "Postgres full-text indexes and keyword-hybrid search are not supported.",
                ));
            }
            if let Some(vector) = field.as_vector() {
                IndexOptions::read(field, vector)?;
                continue;
            }
            if field.ty().and_then(column_type).is_none() {
                return Err(needs_type(field));
            }
            let mut names = field.provider_options().keys();
            if names.any(|name| name.starts_with("postgres.")) {
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    "Postgres provider annotations are supported only on vector fields.",
                ));
            }
        }
        Ok(())
    }

    fn quote(&self, name: &str) -> Result<String> {
        quote(name)
    }

    fn table(&self, name: &str) -> Result<String> {
        Ok(format!("{}.{}", quote(&self.schema)?, quote(name)?))
    }

    fn placeholder(&self, number: usize, slot: Slot<'_>) -> String {
        format!("${number}{}", cast(slot))
    }

    fn max_parameters(&self) -> usize {
        usize::from(u16::MAX)
    }

    fn adapt(&self, field: &Field, value: SqlValue) -> Result<SqlValue> {
        let wrong = |what: &str| {
            Error::new(
                ErrorKind::InvalidValue,
                format!("Field '{}' {what}", field.name()),
            )
        };
        let value = match value {
            SqlValue::Text(text) if text.contains('\0') => {
                return Err(wrong("cannot have NUL in a text."));
            }
            SqlValue::Json(json) if has_nul(&json) => {
                return Err(wrong("cannot have NUL in a text."));
            }
            SqlValue::Vector(vector @ (Vector::F32(_) | Vector::F16(_))) => {
                SqlValue::Vector(vector)
            }
            SqlValue::Vector(vector) => {
                SqlValue::Vector(vector.into_element(&Element::Float32).map_err(|error| {
                    wrong("needs numbers that a 32 bit float can have.").with_source(error)
                })?)
            }
            value => value,
        };
        if let SqlValue::Vector(Vector::F32(numbers)) = &value
            && Storage::of(field)? == Storage::Half
            && numbers.iter().any(|number| number.abs() >= HALF_LIMIT)
        {
            return Err(wrong("needs numbers that a 16 bit float can have."));
        }
        Ok(value)
    }

    fn selected(&self, field: &Field, column: &str) -> String {
        match Storage::of(field) {
            // The driver reads only one form of a vector.
            Ok(Storage::Half) if field.as_vector().is_some() => format!("{column}::vector"),
            _ => column.to_owned(),
        }
    }

    /// A table that somebody else made can have a collation in which `a` and `B` have another order.
    fn comparable(&self, field: &Field, column: &str) -> String {
        match field.ty() {
            Some(FieldType::Text) => format!("{column} COLLATE \"C\""),
            _ => column.to_owned(),
        }
    }

    fn has_equality(&self, _: &FieldType) -> bool {
        true
    }

    fn has_order(&self, ty: &FieldType) -> bool {
        !is_json(ty) && !matches!(ty, FieldType::Bool | FieldType::Bytes)
    }

    fn can_sort(&self, ty: &FieldType) -> bool {
        !is_json(ty)
    }

    fn check_pattern(&self, pattern: &str) -> Result<()> {
        if pattern.contains('\0') {
            let text = "PostgreSQL cannot have NUL in a text.";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        Ok(())
    }

    fn has_item(&self, column: &str, parameter: &str) -> Option<String> {
        // The server can run the function also for a row that another part of the condition leaves out, so it must take every value.
        Some(format!(
            "EXISTS (SELECT 1 FROM jsonb_array_elements(CASE WHEN jsonb_typeof({column}) = 'array' THEN {column} \
             ELSE '[]'::jsonb END) AS item(value) WHERE item.value = {parameter})"
        ))
    }

    fn create(&self, table: &Table, options: &JsonMap) -> Result<Vec<Step>> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Options {
            create_indexes: Option<bool>,
        }
        let options: Options = read_options(options)?;
        let mut columns = Vec::with_capacity(table.columns.len());
        for Column { field, text, .. } in &table.columns {
            columns.push(if let Some(vector) = field.as_vector() {
                let storage = Storage::of(field)?.name();
                format!("{text} \"{storage}\"({})", vector.dimensions)
            } else {
                let ty = field.ty().and_then(column_type);
                let ty = ty.ok_or_else(|| needs_type(field))?;
                format!("{text} {ty}{}", key_rule(field))
            });
        }
        // Two callers that create the same table at the same time get an error from the server, also with `IF NOT EXISTS`.
        let lock = Statement::new("SELECT pg_advisory_xact_lock(hashtextextended($1::text, 0))");
        let create = format!(
            "CREATE TABLE IF NOT EXISTS {} ({})",
            table.text,
            columns.join(", ")
        );
        let mut steps = vec![
            Step::run(lock.value(table.text.as_str())),
            Step::run(Statement::new(create)),
        ];
        if options.create_indexes.unwrap_or(true) {
            for column in &table.columns {
                steps.extend(crate::index::steps(&self.schema, table, column)?);
            }
        }
        Ok(steps)
    }

    fn find_table(&self, name: &str) -> Statement {
        Statement::new(
            "SELECT 1 FROM information_schema.tables \
             WHERE table_schema = $1::text AND table_name = $2::text AND table_type = 'BASE TABLE'",
        )
        .value(self.schema.as_str())
        .value(name)
    }

    fn list_tables(&self) -> Statement {
        Statement::new(
            "SELECT table_name::text FROM information_schema.tables \
             WHERE table_schema = $1::text AND table_type = 'BASE TABLE' ORDER BY table_name",
        )
        .value(self.schema.as_str())
    }

    fn plan(&self, _: &Field, vector: &VectorField, options: &JsonMap) -> Result<SearchPlan> {
        search::plan(&vector.index, options)
    }

    fn score(
        &self,
        table: &Table,
        column: &Column,
        vector: &VectorField,
        parameter: &str,
    ) -> Scored {
        let (operator, _) = operator(&vector.metric);
        let distance = format!("(t.{} {operator} {parameter})", column.text);
        Scored {
            from: format!("{} t", table.text),
            // NaN is greater than infinity here. A vector of zeros has no direction, so its cosine distance is NaN.
            is_number: format!("{distance} < 'Infinity'::double precision"),
            distance,
        }
    }

    fn ranking(&self, distance: &str, key: &str, plan: &SearchPlan) -> String {
        if plan.approximate {
            // The server uses the index only when the order is this distance and nothing else.
            format!("{distance} ASC")
        } else {
            // The sum keeps the server away from an index that can miss a match.
            format!("{distance} + 0 ASC, {key} ASC")
        }
    }
}

fn key_rule(field: &Field) -> &'static str {
    match field.ty() {
        _ if !field.is_key() => "",
        Some(FieldType::Integer) if field.is_auto_generated() => {
            " GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY"
        }
        Some(FieldType::Uuid) if field.is_auto_generated() => {
            " DEFAULT pg_catalog.gen_random_uuid() PRIMARY KEY"
        }
        Some(FieldType::Text) if field.is_auto_generated() => {
            " DEFAULT pg_catalog.gen_random_uuid()::text PRIMARY KEY"
        }
        _ => " PRIMARY KEY",
    }
}

#[cfg(test)]
mod tests {
    use agent_framework_sql::translate;
    use agent_framework_vectors::conformance::check_translation;

    use super::*;

    #[test]
    fn no_value_gets_into_the_text() {
        let dialect = Postgres::new("public".to_owned()).unwrap();
        check_translation(|condition| Ok(translate(&dialect, condition)?.text))
            .unwrap()
            .assert();
    }

    #[test]
    fn a_name_is_never_cut() {
        for name in ["", "x\0y", &"a".repeat(64), &"\u{e9}".repeat(32)] {
            assert_eq!(quote(name).unwrap_err().kind(), ErrorKind::InvalidValue);
        }
        assert_eq!(quote("public.documents").unwrap(), "\"public.documents\"");
        assert_eq!(quote(&"a".repeat(63)).unwrap().len(), 65);
    }
}
