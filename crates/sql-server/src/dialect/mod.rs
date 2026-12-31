//! The text of statements for SQL Server.

mod names;
mod table;

use agent_framework_sql::{
    Column, Comparison, Dialect, Scored, Slot, SqlValue, Statement, Step, Table, Upsert,
    needs_type, no_options,
};
use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::store::Capabilities;
use agent_framework_vectors::{
    Definition, Element, Field, FieldType, IndexKind, Metric, Order, Vector, VectorField,
};
use serde_json::Number;

use names::{COLLATION, column_type, quote};

const NAME: &str = "SQL Server";
/// The server takes 2100. The rest is for the values that its own procedures add.
const MAX_PARAMETERS: usize = 2000;
const MAX_DIMENSIONS: usize = 1998;
/// The first and the last day of the type `DATE`: 0001-01-01 and 9999-12-31.
const DAYS: std::ops::RangeInclusive<i32> = -719_162..=2_932_896;
const MICROS_OF_A_DAY: i64 = 86_400_000_000;

/// One schema of a database.
pub(crate) struct SqlServer {
    schema: String,
}

impl SqlServer {
    pub(crate) fn new(schema: String) -> Result<Self> {
        quote(&schema)?;
        Ok(Self { schema })
    }
}

fn is_json(ty: &FieldType) -> bool {
    matches!(ty, FieldType::List(_) | FieldType::Json)
}

fn metric(metric: &Metric) -> &'static str {
    match metric {
        Metric::DotProduct | Metric::NegativeDotProduct => "dot",
        Metric::EuclideanDistance => "euclidean",
        // The capabilities let no other metric come here.
        _ => "cosine",
    }
}

/// Checks a field that is no vector.
fn check_plain(field: &Field) -> Result<()> {
    let refused = |text: String| Err(Error::new(ErrorKind::Unsupported, text));
    if field.is_full_text_indexed() {
        return refused("SQL Server full-text indexes are not supported by this store.".to_owned());
    }
    let Some(ty) = field.ty().filter(|ty| column_type(field, ty).is_some()) else {
        return Err(needs_type(field));
    };
    if field.is_indexed() && (is_json(ty) || *ty == FieldType::Bytes) {
        return refused(format!(
            "SQL Server cannot index the '{ty}' field '{}'.",
            field.name()
        ));
    }
    Ok(())
}

/// Checks the length of a text for a column with an index.
fn check_text(field: &Field, text: &str) -> Result<()> {
    let wrong = |text: String| Err(Error::new(ErrorKind::InvalidValue, text));
    if (field.is_key() || field.is_indexed()) && text.encode_utf16().count() > 450 {
        return wrong(format!(
            "Field '{}' exceeds the indexed NVARCHAR(450) limit.",
            field.name()
        ));
    }
    if field.is_key() && text.ends_with(' ') {
        // Else the key `a ` would overwrite the record with the key `a`.
        return wrong(
            "SQL Server string keys cannot end in a space; SQL Server ignores trailing spaces in keys."
                .to_owned(),
        );
    }
    Ok(())
}

impl Dialect for SqlServer {
    fn name(&self) -> &'static str {
        NAME
    }

    fn capabilities(&self) -> Capabilities {
        let keys = [FieldType::Text, FieldType::Integer, FieldType::Uuid];
        Capabilities::new(NAME)
            .key_types(keys.clone())
            .auto_key_types(keys)
            .elements([Element::Float32])
            .index_kinds([IndexKind::Default, IndexKind::Flat])
            .metrics([
                Metric::Default,
                Metric::CosineDistance,
                Metric::CosineSimilarity,
                Metric::DotProduct,
                Metric::NegativeDotProduct,
                Metric::EuclideanDistance,
            ])
    }

    fn check(&self, definition: &Definition) -> Result<()> {
        for field in definition.fields() {
            let mut names = field.provider_options().keys();
            if names.any(|name| name.starts_with("sql_server.")) {
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    "SQL Server has no provider annotations.",
                ));
            }
            match field.as_vector() {
                Some(vector) if !(1..=MAX_DIMENSIONS).contains(&vector.dimensions) => {
                    return Err(Error::new(
                        ErrorKind::InvalidValue,
                        "SQL Server vector dimensions must be an integer between 1 and 1998.",
                    ));
                }
                Some(_) => {}
                None => check_plain(field)?,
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

    /// A null has the type of a text on its way to the server. The server changes it to each other type, but to these two only when the
    /// statement says it.
    fn placeholder(&self, number: usize, slot: Slot<'_>) -> String {
        let Slot::Field(field) = slot else {
            return format!("@P{number}");
        };
        if let Some(vector) = field.as_vector() {
            return format!("CAST(@P{number} AS VECTOR({}))", vector.dimensions);
        }
        if field.ty() == Some(&FieldType::Bytes) {
            return format!("CONVERT(VARBINARY(MAX), @P{number})");
        }
        format!("@P{number}")
    }

    fn max_parameters(&self) -> usize {
        MAX_PARAMETERS
    }

    fn adapt(&self, field: &Field, value: SqlValue) -> Result<SqlValue> {
        let wrong = |what: &str| {
            Error::new(
                ErrorKind::InvalidValue,
                format!("Field '{}' {what}", field.name()),
            )
        };
        let has_day = |days: i64| i32::try_from(days).is_ok_and(|days| DAYS.contains(&days));
        match &value {
            SqlValue::Text(text) => check_text(field, text)?,
            SqlValue::Date(days) if !has_day((*days).into()) => {
                return Err(wrong("needs a date in the years 1 to 9999."));
            }
            SqlValue::DateTime(micros) if !has_day(micros.div_euclid(MICROS_OF_A_DAY)) => {
                return Err(wrong("needs a time in the years 1 to 9999."));
            }
            _ => {}
        }
        let SqlValue::Vector(vector) = value else {
            return Ok(value);
        };
        let vector = vector
            .into_element(&Element::Float32)
            .map_err(|error| wrong("needs finite float32 elements.").with_source(error))?;
        let Vector::F32(numbers) = vector else {
            return Err(wrong("needs finite float32 elements."));
        };
        // The driver does not know the type `VECTOR`, and the server reads and writes it as JSON.
        let text = serde_json::to_string(&numbers);
        let text =
            text.map_err(|error| wrong("needs finite float32 elements.").with_source(error))?;
        Ok(SqlValue::Text(text))
    }

    fn truth(&self, value: bool) -> &'static str {
        if value { "1 = 1" } else { "1 = 0" }
    }

    /// A table that somebody else made can have a collation in which `a` and `A` are equal.
    fn comparable(&self, field: &Field, column: &str) -> String {
        match field.ty() {
            Some(FieldType::Text) => format!("{column} COLLATE {COLLATION}"),
            _ => column.to_owned(),
        }
    }

    fn compare(&self, ty: &FieldType, column: &str, how: Comparison, parameter: &str) -> String {
        let plain = format!("{column} {} {parameter}", how.sign());
        if *ty != FieldType::Text {
            return plain;
        }
        // For `=` the texts `a` and `a ` are equal, in each collation, but their bytes are not. The first part is for the index.
        format!(
            "{plain} AND CONVERT(VARBINARY(MAX), {column}) = CONVERT(VARBINARY(MAX), CONVERT(NVARCHAR(MAX), {parameter}))"
        )
    }

    fn has_equality(&self, ty: &FieldType) -> bool {
        !is_json(ty)
    }

    fn has_order(&self, ty: &FieldType) -> bool {
        matches!(
            ty,
            FieldType::Integer | FieldType::Float | FieldType::Date | FieldType::DateTime
        )
    }

    fn can_sort(&self, ty: &FieldType) -> bool {
        !is_json(ty) && *ty != FieldType::Bytes
    }

    fn check_number(&self, field: &Field, _: Comparison, number: &Number) -> Result<()> {
        if field.ty() == Some(&FieldType::Integer) && !number.is_f64() && !number.is_i64() {
            return Err(Error::new(
                ErrorKind::InvalidValue,
                "Integer filter values must fit in the SQL Server bigint range.",
            ));
        }
        Ok(())
    }

    fn escape_pattern(&self, text: &str) -> String {
        text.replace('!', "!!")
            .replace('%', "!%")
            .replace('_', "!_")
            .replace('[', "[[]")
    }

    fn check_pattern(&self, pattern: &str) -> Result<()> {
        let wrong = |text: &str| Err(Error::new(ErrorKind::InvalidValue, text));
        if pattern.contains('\0') {
            return wrong("SQL Server LIKE does not support NUL characters.");
        }
        if pattern.encode_utf16().count() * 2 > 8000 {
            return wrong("SQL Server LIKE patterns cannot exceed 8000 bytes.");
        }
        Ok(())
    }

    fn order(&self, column: &str, order: Order) -> String {
        let direction = match order {
            Order::Ascending => "ASC",
            Order::Descending => "DESC",
        };
        format!("CASE WHEN {column} IS NULL THEN 1 ELSE 0 END, {column} {direction}")
    }

    fn page(&self, top: &str, skip: &str) -> String {
        format!("OFFSET {skip} ROWS FETCH NEXT {top} ROWS ONLY")
    }

    fn create(&self, table: &Table, options: &JsonMap) -> Result<Vec<Step>> {
        no_options(options)?;
        table::create(&self.schema, table)
    }

    fn find_table(&self, name: &str) -> Statement {
        table::find(&self.schema, name)
    }

    fn list_tables(&self) -> Statement {
        table::list(&self.schema)
    }

    fn upsert(&self, table: &Table) -> Upsert {
        Upsert {
            text: table::upsert(self, table),
            returns_key: true,
        }
    }

    fn insert(&self, table: &Table) -> String {
        table::insert(self, table, table.others())
    }

    fn missing_key(&self, table: &Table, keyed: bool) -> Error {
        if keyed && table::is_identity(table) {
            return Error::new(
                ErrorKind::Unsupported,
                "SQL Server IDENTITY columns cannot insert an explicit new key; omit it to generate a key.",
            );
        }
        Error::new(
            ErrorKind::IntegrationInvalidResponse,
            "SQL Server did not return an inserted key.",
        )
    }

    fn score(
        &self,
        table: &Table,
        column: &Column,
        vector: &VectorField,
        parameter: &str,
    ) -> Scored {
        let metric = metric(&vector.metric);
        Scored {
            // The name `d` keeps the distance in one place, so the server computes it once.
            from: format!(
                "{} AS t CROSS APPLY (VALUES (VECTOR_DISTANCE('{metric}', {parameter}, t.{}))) AS d([distance])",
                table.text, column.text
            ),
            distance: "d.[distance]".to_owned(),
            is_number: "d.[distance] IS NOT NULL".to_owned(),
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
        let dialect = SqlServer::new("dbo".to_owned()).unwrap();
        check_translation(|condition| Ok(translate(&dialect, condition)?.text))
            .unwrap()
            .assert();
    }
}
