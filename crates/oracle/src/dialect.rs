//! The text of statements for Oracle.

use agent_framework_sql::{
    Column, Comparison, Dialect, Scored, Slot, SqlValue, Statement, Step, Table, Upsert,
    needs_type, no_options,
};
use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::store::Capabilities;
use agent_framework_vectors::{
    Definition, Element, Field, FieldType, IndexKind, Metric, VectorField,
};
use serde_json::Number;

const NAME: &str = "Oracle";
/// The server takes no more in one statement.
const MAX_PARAMETERS: usize = 65_535;
const MAX_KEYS: usize = 500;
const MAX_DIMENSIONS: usize = 65_535;
const MAX_NAME_BYTES: usize = 128;
const MAX_KEY_BYTES: usize = 512;
const MAX_TEXT_BYTES: usize = 4000;

/// The schema of the user.
pub(crate) struct Oracle;

fn wrong(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidValue, text.into())
}

fn refused(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::Unsupported, text.into())
}

fn column_type(field: &Field) -> Result<String> {
    if let Some(vector) = field.as_vector() {
        let element = match vector.element {
            Element::Float64 => "FLOAT64",
            Element::Int8 => "INT8",
            // The capabilities let no other one come here.
            _ => "FLOAT32",
        };
        return Ok(format!("VECTOR({}, {element})", vector.dimensions));
    }
    let ty = match field.ty() {
        Some(FieldType::Text) if field.is_key() => format!("VARCHAR2({MAX_KEY_BYTES} BYTE)"),
        Some(FieldType::Text) => format!("VARCHAR2({MAX_TEXT_BYTES} BYTE)"),
        Some(FieldType::Uuid) if field.is_key() => "VARCHAR2(36 BYTE)".to_owned(),
        Some(FieldType::Integer) => "NUMBER(19,0)".to_owned(),
        Some(FieldType::Float) => "BINARY_DOUBLE".to_owned(),
        Some(FieldType::Bool) => "NUMBER(1,0)".to_owned(),
        _ => return Err(needs_type(field)),
    };
    Ok(ty)
}

fn metric(metric: &Metric) -> &'static str {
    match metric {
        Metric::DotProduct | Metric::NegativeDotProduct => "DOT",
        Metric::EuclideanDistance => "EUCLIDEAN",
        Metric::EuclideanSquaredDistance => "EUCLIDEAN_SQUARED",
        Metric::Manhattan => "MANHATTAN",
        // The capabilities let no other metric come here.
        _ => "COSINE",
    }
}

/// The columns with their placeholders, in the form of a table. So each placeholder is in the statement once.
fn source(dialect: &Oracle, table: &Table) -> String {
    let columns = table.columns.iter().enumerate();
    let columns = columns.map(|(index, Column { field, text, .. })| {
        let place = dialect.placeholder(index + 1, Slot::Field(field));
        format!("{place} AS {text}")
    });
    let columns: Vec<_> = columns.collect();
    format!("(SELECT {} FROM DUAL)", columns.join(", "))
}

impl Dialect for Oracle {
    fn name(&self) -> &'static str {
        NAME
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::new(NAME)
            .key_types([FieldType::Text, FieldType::Integer, FieldType::Uuid])
            .elements([Element::Float32, Element::Float64, Element::Int8])
            .index_kinds([IndexKind::Default, IndexKind::Flat])
            .metrics([
                Metric::Default,
                Metric::CosineDistance,
                Metric::CosineSimilarity,
                Metric::DotProduct,
                Metric::NegativeDotProduct,
                Metric::EuclideanDistance,
                Metric::EuclideanSquaredDistance,
                Metric::Manhattan,
            ])
    }

    fn check(&self, definition: &Definition) -> Result<()> {
        if definition.vectors().next().is_none() {
            return Err(wrong("Oracle collections require a vector field."));
        }
        for field in definition.fields() {
            let mut names = field.provider_options().keys();
            if names.any(|name| name.starts_with("oracle.")) {
                return Err(refused("Oracle provider annotations are not supported."));
            }
            if field.is_indexed() || field.is_full_text_indexed() {
                return Err(refused(
                    "Oracle data and full-text indexes are not supported.",
                ));
            }
            let dimensions = field.as_vector().map(|vector| vector.dimensions);
            if dimensions.is_some_and(|count| !(1..=MAX_DIMENSIONS).contains(&count)) {
                return Err(wrong(
                    "Oracle vector dimensions must be an integer between 1 and 65535.",
                ));
            }
            column_type(field)?;
        }
        Ok(())
    }

    fn quote(&self, name: &str) -> Result<String> {
        if name.is_empty() || name.contains('\0') || name.len() > MAX_NAME_BYTES {
            return Err(wrong(
                "Oracle identifiers must contain 1-128 UTF-8 bytes and no NUL.",
            ));
        }
        Ok(format!("\"{}\"", name.replace('"', "\"\"")))
    }

    fn placeholder(&self, number: usize, _: Slot<'_>) -> String {
        format!(":{number}")
    }

    fn max_parameters(&self) -> usize {
        MAX_PARAMETERS
    }

    fn max_keys(&self) -> usize {
        MAX_KEYS
    }

    fn adapt(&self, field: &Field, value: SqlValue) -> Result<SqlValue> {
        let name = field.name();
        Ok(match value {
            SqlValue::Text(text) => {
                let most = if field.is_key() {
                    MAX_KEY_BYTES
                } else {
                    MAX_TEXT_BYTES
                };
                if text.is_empty() {
                    return Err(wrong(format!(
                        "Field '{name}' has an empty string, and Oracle cannot store it distinctly from NULL."
                    )));
                }
                if text.len() > most {
                    return Err(wrong(format!("Field '{name}' exceeds {most} UTF-8 bytes.")));
                }
                SqlValue::Text(text)
            }
            SqlValue::Uuid(uuid) => SqlValue::Text(uuid.to_string()),
            SqlValue::Bool(value) => SqlValue::Integer(value.into()),
            SqlValue::Vector(vector) => {
                let element = field.as_vector().map(|vector| &vector.element);
                let element = element.unwrap_or(&Element::Float32);
                let vector = vector.into_element(element).map_err(|error| {
                    wrong(format!("Field '{name}' needs finite {element} elements."))
                        .with_source(error)
                })?;
                SqlValue::Vector(vector)
            }
            value => value,
        })
    }

    fn truth(&self, value: bool) -> &'static str {
        if value { "1=1" } else { "1=0" }
    }

    fn has_equality(&self, _: &FieldType) -> bool {
        true
    }

    fn has_order(&self, ty: &FieldType) -> bool {
        matches!(ty, FieldType::Integer | FieldType::Float)
    }

    fn can_sort(&self, _: &FieldType) -> bool {
        true
    }

    fn check_pattern(&self, pattern: &str) -> Result<()> {
        if pattern.len() > MAX_TEXT_BYTES {
            return Err(wrong(
                "Oracle LIKE patterns cannot exceed 4000 UTF-8 bytes.",
            ));
        }
        Ok(())
    }

    fn page(&self, top: &str, skip: &str) -> String {
        format!("OFFSET {skip} ROWS FETCH NEXT {top} ROWS ONLY")
    }

    fn create(&self, table: &Table, options: &JsonMap) -> Result<Vec<Step>> {
        no_options(options)?;
        let columns = table.columns.iter().map(|Column { field, text, .. }| {
            let rule = if field.is_key() { " PRIMARY KEY" } else { "" };
            Ok(format!("{text} {}{rule}", column_type(field)?))
        });
        let columns = columns.collect::<Result<Vec<_>>>()?.join(", ");
        let create = format!("CREATE TABLE IF NOT EXISTS {} ({columns})", table.text);
        Ok(vec![
            Step::run(Statement::new(create)),
            // The server also says nothing when a view has the name.
            Step::check(
                self.find_table(&table.name),
                "Something else in the Oracle schema has the name of the collection.",
            ),
        ])
    }

    fn drop_table(&self, table: &str) -> Statement {
        Statement::new(format!("DROP TABLE IF EXISTS {table} PURGE"))
    }

    fn find_table(&self, name: &str) -> Statement {
        Statement::new("SELECT 1 FROM USER_TABLES WHERE TABLE_NAME = :1").value(name)
    }

    fn list_tables(&self) -> Statement {
        Statement::new("SELECT TABLE_NAME FROM USER_TABLES ORDER BY TABLE_NAME")
    }

    fn upsert(&self, table: &Table) -> Upsert {
        let key = &table.key.text;
        let set = table.others().map(|column| {
            let name = &column.text;
            format!("target.{name} = source.{name}")
        });
        let set: Vec<_> = set.collect();
        let names = table.columns.iter().map(|column| column.text.as_str());
        let names: Vec<_> = names.collect();
        let values: Vec<_> = names.iter().map(|name| format!("source.{name}")).collect();
        let text = format!(
            "MERGE INTO {} target USING {} source ON (target.{key} = source.{key}) \
             WHEN MATCHED THEN UPDATE SET {} WHEN NOT MATCHED THEN INSERT ({}) VALUES ({})",
            table.text,
            source(self, table),
            set.join(", "),
            names.join(", "),
            values.join(", ")
        );
        Upsert {
            text,
            returns_key: false,
        }
    }

    fn check_number(&self, field: &Field, how: Comparison, number: &Number) -> Result<()> {
        if how == Comparison::Equal || field.ty() != Some(&FieldType::Integer) {
            return Ok(());
        }
        let is_whole = number.as_f64().is_some_and(|float| float.fract() == 0.0);
        if number.is_f64() && !is_whole {
            return Err(refused(
                "Oracle integer range filters require integer operands.",
            ));
        }
        Ok(())
    }

    fn score(
        &self,
        table: &Table,
        column: &Column,
        vector: &VectorField,
        parameter: &str,
    ) -> Scored {
        let distance = format!(
            "VECTOR_DISTANCE(t.{}, {parameter}, {})",
            column.text,
            metric(&vector.metric)
        );
        Scored {
            from: format!("{} t", table.text),
            is_number: format!("{distance} IS NOT NAN"),
            distance,
        }
    }
}

#[cfg(test)]
mod tests {
    use agent_framework_sql::translate;
    use agent_framework_vectors::conformance::check_translation;

    use super::*;

    #[test]
    fn no_value_gets_into_the_text() {
        check_translation(|condition| Ok(translate(&Oracle, condition)?.text))
            .unwrap()
            .assert();
    }
}
