//! Tables, their indexes, and the statements that write into them.

use agent_framework_sql::{Column, Dialect, Slot, Statement, Step, Table, needs_type, short_name};
use agent_framework_types::Result;
use agent_framework_vectors::{Field, FieldType};

use super::names::{column_type, quote};

const TABLES: &str = "sys.tables AS t JOIN sys.schemas AS s ON t.schema_id = s.schema_id";

/// The two values are the schema and the name.
pub(super) fn find(schema: &str, name: &str) -> Statement {
    let text = format!("SELECT 1 FROM {TABLES} WHERE s.name = @P1 AND t.name = @P2");
    Statement::new(text).value(schema).value(name)
}

pub(super) fn list(schema: &str) -> Statement {
    let text = format!(
        "SELECT t.name FROM {TABLES} WHERE s.name = @P1 AND t.is_ms_shipped = 0 ORDER BY t.name"
    );
    Statement::new(text).value(schema)
}

pub(super) fn create(schema: &str, table: &Table) -> Result<Vec<Step>> {
    let mut columns = Vec::with_capacity(table.columns.len());
    for Column { field, text, .. } in &table.columns {
        columns.push(match (field.as_vector(), field.ty()) {
            (Some(vector), _) => format!("{text} VECTOR({}) NULL", vector.dimensions),
            (None, Some(ty)) => {
                let kind = column_type(field, ty).ok_or_else(|| needs_type(field))?;
                format!("{text} {kind}{}", rule(field, ty))
            }
            (None, None) => return Err(needs_type(field)),
        });
    }
    let found = find(schema, &table.name);
    let create = Statement {
        text: format!(
            "IF NOT EXISTS ({}) CREATE TABLE {} ({})",
            found.text,
            table.text,
            columns.join(", ")
        ),
        values: found.values,
    };
    let mut steps = vec![lock(schema, table), Step::run(create)];
    for column in &table.columns {
        if column.field.is_indexed() {
            steps.push(Step::run(index(schema, table, column)?));
        }
    }
    Ok(steps)
}

/// Two callers can find no table at the same time, and then the second one gets an error. The lock ends with the transaction.
fn lock(schema: &str, table: &Table) -> Step {
    let text = "DECLARE @lock INT; EXEC @lock = sp_getapplock @Resource = @P1, @LockMode = 'Exclusive', @LockTimeout = 20000; \
                SELECT 1 WHERE @lock >= 0";
    let name = short_name("af_sql_", &[schema, &table.name]);
    let error = "Another caller has been creating this SQL Server collection for 20 seconds.";
    Step::check(Statement::new(text).value(name.as_str()), error)
}

fn index(schema: &str, table: &Table, column: &Column) -> Result<Statement> {
    // The same name as in Python, so that both find an index that is there.
    let names = [schema, &table.name, column.field.storage_name()];
    let name = short_name("af_sql_", &names);
    let text = format!(
        "IF NOT EXISTS (SELECT 1 FROM {TABLES} JOIN sys.indexes AS i ON i.object_id = t.object_id \
         WHERE s.name = @P1 AND t.name = @P2 AND i.name = @P3) CREATE INDEX {} ON {} ({})",
        quote(&name)?,
        table.text,
        column.text
    );
    let statement = Statement::new(text)
        .value(schema)
        .value(table.name.as_str());
    Ok(statement.value(name.as_str()))
}

fn rule(field: &Field, ty: &FieldType) -> &'static str {
    if !field.is_key() {
        return " NULL";
    }
    match ty {
        FieldType::Integer if field.is_auto_generated() => " IDENTITY(1,1) NOT NULL PRIMARY KEY",
        FieldType::Uuid if field.is_auto_generated() => " DEFAULT NEWID() NOT NULL PRIMARY KEY",
        FieldType::Text if field.is_auto_generated() => {
            " DEFAULT CONVERT(NVARCHAR(36), NEWID()) NOT NULL PRIMARY KEY"
        }
        _ => " NOT NULL PRIMARY KEY",
    }
}

/// The server makes the numbers of such a key, and takes no other ones.
pub(super) fn is_identity(table: &Table) -> bool {
    let key = &table.key.field;
    key.is_auto_generated() && key.ty() == Some(&FieldType::Integer)
}

/// Changes the record that is there, or inserts it. The lock of the first part also covers a key that is not there, so no other caller can
/// insert it in between.
pub(super) fn upsert(dialect: &dyn Dialect, table: &Table) -> String {
    let key = &table.key.text;
    let mut key_place = String::new();
    let mut set = Vec::with_capacity(table.columns.len());
    for (index, column) in table.columns.iter().enumerate() {
        let place = dialect.placeholder(index + 1, Slot::Field(&column.field));
        if column.field.is_key() {
            key_place = place;
        } else {
            set.push(format!("{} = {place}", column.text));
        }
    }
    let lock = "WITH (UPDLOCK, HOLDLOCK)";
    let change = if set.is_empty() {
        format!(
            "SELECT {key} FROM {} {lock} WHERE {key} = {key_place}",
            table.text
        )
    } else {
        format!(
            "UPDATE {} {lock} SET {} OUTPUT INSERTED.{key} WHERE {key} = {key_place}",
            table.text,
            set.join(", ")
        )
    };
    if is_identity(table) {
        return change;
    }
    let insert = insert(dialect, table, table.columns.iter());
    format!("{change}; IF @@ROWCOUNT = 0 {insert}")
}

/// The placeholders are for these columns.
pub(super) fn insert<'a>(
    dialect: &dyn Dialect,
    table: &Table,
    columns: impl Iterator<Item = &'a Column>,
) -> String {
    let (names, places): (Vec<_>, Vec<_>) = columns
        .enumerate()
        .map(|(index, column)| {
            let place = dialect.placeholder(index + 1, Slot::Field(&column.field));
            (column.text.as_str(), place)
        })
        .unzip();
    let output = format!("OUTPUT INSERTED.{}", table.key.text);
    if names.is_empty() {
        return format!("INSERT INTO {} {output} DEFAULT VALUES", table.text);
    }
    format!(
        "INSERT INTO {} ({}) {output} VALUES ({})",
        table.text,
        names.join(", "),
        places.join(", ")
    )
}
