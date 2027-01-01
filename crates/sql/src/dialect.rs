//! What is different in the text of one database.

use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::store::Capabilities;
use agent_framework_vectors::{
    Definition, Field, FieldType, Key, Order, VectorField, read_options,
};
use serde_json::Number;

use crate::statement::Statement;
use crate::table::{Column, Table};
use crate::value::SqlValue;

/// What a parameter is for. A database can need a type next to its placeholder.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub enum Slot<'a> {
    /// A value of this field. It can be null.
    Field(&'a Field),
    /// A text.
    Text,
    /// JSON.
    Json,
    /// A whole number.
    Integer,
    /// A number.
    Float,
}

/// How two values are compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Comparison {
    /// Equal.
    Equal,
    /// Greater.
    Greater,
    /// Greater or equal.
    GreaterOrEqual,
    /// Less.
    Less,
    /// Less or equal.
    LessOrEqual,
}

impl Comparison {
    /// The sign in SQL.
    #[must_use]
    pub const fn sign(self) -> &'static str {
        match self {
            Self::Equal => "=",
            Self::Greater => ">",
            Self::GreaterOrEqual => ">=",
            Self::Less => "<",
            Self::LessOrEqual => "<=",
        }
    }
}

/// One step on the way to a new table.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Step {
    /// The statement.
    pub statement: Statement,
    /// The error when the statement gives no row.
    pub needs_row: Option<&'static str>,
}

impl Step {
    /// Runs a statement.
    #[must_use]
    pub fn run(statement: Statement) -> Self {
        Self {
            statement,
            needs_row: None,
        }
    }

    /// Runs a statement, and stops with this error when it gives no row.
    #[must_use]
    pub fn check(statement: Statement, error: &'static str) -> Self {
        Self {
            statement,
            needs_row: Some(error),
        }
    }
}

/// A statement that writes a record with its key.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Upsert {
    /// The text. The placeholder of a column is its place in the definition.
    pub text: String,
    /// The statement gives the key back. When it does not, the store trusts that no error is a success.
    pub returns_key: bool,
}

impl Upsert {
    /// A statement with this text. `returns_key` says whether it gives the key back.
    #[must_use]
    pub fn new(text: impl Into<String>, returns_key: bool) -> Self {
        Self {
            text: text.into(),
            returns_key,
        }
    }
}

/// Where a search reads, and its distance.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Scored {
    /// The text after `FROM`. The table has the name `t` in it.
    pub from: String,
    /// The distance. A smaller one is better, whatever the metric is.
    pub distance: String,
    /// The condition for a distance that is a number.
    pub is_number: String,
}

impl Scored {
    /// A search that reads `from`, with this distance and this condition for a distance that is a number.
    #[must_use]
    pub fn new(
        from: impl Into<String>,
        distance: impl Into<String>,
        is_number: impl Into<String>,
    ) -> Self {
        Self {
            from: from.into(),
            distance: distance.into(),
            is_number: is_number.into(),
        }
    }
}

/// How a search runs.
#[derive(Debug, Clone, Default)]
pub struct SearchPlan {
    /// The search uses an index that can miss a match.
    pub approximate: bool,
    /// Statements before the search, in the same transaction.
    pub settings: Vec<Statement>,
}

/// What is different in the text of one database.
///
/// The text of a statement has the alias `t` for the table where it reads.
pub trait Dialect: Send + Sync + 'static {
    /// The name of the database, for messages.
    fn name(&self) -> &'static str;

    /// What the store can do.
    fn capabilities(&self) -> Capabilities;

    /// Checks the rules of the database for a definition.
    ///
    /// # Errors
    ///
    /// The database cannot keep these records.
    fn check(&self, definition: &Definition) -> Result<()>;

    /// Quotes a name.
    ///
    /// # Errors
    ///
    /// The database does not take the name, or would cut it.
    fn quote(&self, name: &str) -> Result<String>;

    /// Quotes the name of a table, with its schema.
    ///
    /// # Errors
    ///
    /// The database does not take the name, or would cut it.
    fn table(&self, name: &str) -> Result<String> {
        self.quote(name)
    }

    /// The placeholder for a value. The first one has the number 1.
    fn placeholder(&self, number: usize, slot: Slot<'_>) -> String;

    /// The most values of one statement.
    fn max_parameters(&self) -> usize;

    /// The most keys of one statement.
    fn max_keys(&self) -> usize {
        1000
    }

    /// Checks a value for a field, and changes it to what the database keeps. It also gets the values of filters.
    ///
    /// # Errors
    ///
    /// The database cannot keep the value as it is.
    fn adapt(&self, field: &Field, value: SqlValue) -> Result<SqlValue> {
        let _ = field;
        Ok(value)
    }

    /// The condition that is always true, or never.
    fn truth(&self, value: bool) -> &'static str {
        if value { "TRUE" } else { "FALSE" }
    }

    /// The column in the list after `SELECT`, for example with a cast to a type that the driver can read.
    fn selected(&self, field: &Field, column: &str) -> String {
        let _ = field;
        column.to_owned()
    }

    /// The column in a comparison, for example with its collation.
    fn comparable(&self, field: &Field, column: &str) -> String {
        let _ = field;
        column.to_owned()
    }

    /// Compares a column that is not null with a parameter.
    fn compare(&self, ty: &FieldType, column: &str, how: Comparison, parameter: &str) -> String {
        let _ = ty;
        format!("{column} {} {parameter}", how.sign())
    }

    /// True when a filter can ask for an equal value.
    fn has_equality(&self, ty: &FieldType) -> bool;

    /// True when a filter can ask for a greater or a smaller value.
    fn has_order(&self, ty: &FieldType) -> bool;

    /// True when a list can be in the order of such a field.
    fn can_sort(&self, ty: &FieldType) -> bool;

    /// Refuses a number of a filter. Without it each number is compared exactly, also one that the column cannot have.
    ///
    /// # Errors
    ///
    /// The store does not take the number.
    fn check_number(&self, field: &Field, how: Comparison, number: &Number) -> Result<()> {
        let _ = (field, how, number);
        Ok(())
    }

    /// Escapes a text for `LIKE … ESCAPE '!'`, so that it stands only for itself.
    fn escape_pattern(&self, text: &str) -> String {
        text.replace('!', "!!")
            .replace('%', "!%")
            .replace('_', "!_")
    }

    /// Checks a whole pattern.
    ///
    /// # Errors
    ///
    /// The database does not take it.
    fn check_pattern(&self, pattern: &str) -> Result<()> {
        let _ = pattern;
        Ok(())
    }

    /// The condition for a JSON list that has an item. `None`: the store cannot ask for it.
    fn has_item(&self, column: &str, parameter: &str) -> Option<String> {
        let _ = (column, parameter);
        None
    }

    /// The order of a column. Null comes last in both directions.
    fn order(&self, column: &str, order: Order) -> String {
        let direction = match order {
            Order::Ascending => "ASC",
            Order::Descending => "DESC",
        };
        format!("{column} {direction} NULLS LAST")
    }

    /// The end of a statement that gives one page.
    fn page(&self, top: &str, skip: &str) -> String {
        format!("LIMIT {top} OFFSET {skip}")
    }

    /// The steps to a new table with its indexes. They run in one transaction.
    ///
    /// # Errors
    ///
    /// The options have a mistake.
    fn create(&self, table: &Table, options: &JsonMap) -> Result<Vec<Step>>;

    /// Deletes a table when it is there.
    fn drop_table(&self, table: &str) -> Statement {
        Statement::new(format!("DROP TABLE IF EXISTS {table}"))
    }

    /// Gives a row when the table is there.
    fn find_table(&self, name: &str) -> Statement;

    /// Gives the names of all tables.
    fn list_tables(&self) -> Statement;

    /// Writes a record with its key, and replaces the one that is there.
    fn upsert(&self, table: &Table) -> Upsert {
        let (names, places) = names_and_places(self, table.columns.iter());
        let set: Vec<_> = table
            .others()
            .map(|column| format!("{0} = EXCLUDED.{0}", column.text))
            .collect();
        let key = &table.key.text;
        let set = if set.is_empty() {
            format!("{key} = EXCLUDED.{key}")
        } else {
            set.join(", ")
        };
        let text = format!(
            "INSERT INTO {} ({names}) VALUES ({places}) ON CONFLICT ({key}) DO UPDATE SET {set} RETURNING {key}",
            table.text
        );
        Upsert::new(text, true)
    }

    /// Writes a record without a key, and gives the key that the database made. The placeholders are for the other columns.
    fn insert(&self, table: &Table) -> String {
        let (names, places) = names_and_places(self, table.others());
        let values = if names.is_empty() {
            "DEFAULT VALUES".to_owned()
        } else {
            format!("({names}) VALUES ({places})")
        };
        format!(
            "INSERT INTO {} {values} RETURNING {}",
            table.text, table.key.text
        )
    }

    /// Makes a key in this process, for a database that has no own keys.
    fn make_key(&self, ty: &FieldType) -> Option<Key> {
        let _ = ty;
        None
    }

    /// The error when a write gives no key. `keyed`: the record had one.
    fn missing_key(&self, table: &Table, keyed: bool) -> Error {
        let _ = (table, keyed);
        Error::new(
            ErrorKind::IntegrationInvalidResponse,
            format!("{} did not return an upserted key.", self.name()),
        )
    }

    /// Reads the options of a search.
    ///
    /// # Errors
    ///
    /// An option is not known, or does not fit the index of the field.
    fn plan(&self, field: &Field, vector: &VectorField, options: &JsonMap) -> Result<SearchPlan> {
        let _ = (field, vector);
        no_options(options)?;
        Ok(SearchPlan::default())
    }

    /// The distance between a column and the vector of a search.
    fn score(
        &self,
        table: &Table,
        column: &Column,
        vector: &VectorField,
        parameter: &str,
    ) -> Scored;

    /// The order of a search. `key` makes the order of equal distances the same each time.
    fn ranking(&self, distance: &str, key: &str, plan: &SearchPlan) -> String {
        let _ = plan;
        format!("{distance} ASC, {key} ASC")
    }
}

/// The names and the placeholders of these columns.
fn names_and_places<'a>(
    dialect: &(impl Dialect + ?Sized),
    columns: impl Iterator<Item = &'a Column>,
) -> (String, String) {
    let (names, places): (Vec<_>, Vec<_>) = columns
        .enumerate()
        .map(|(index, column)| {
            let place = dialect.placeholder(index + 1, Slot::Field(&column.field));
            (column.text.as_str(), place)
        })
        .unzip();
    (names.join(", "), places.join(", "))
}

/// Refuses each option.
///
/// # Errors
///
/// There is an option.
pub fn no_options(options: &JsonMap) -> Result<()> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct None {}
    read_options::<None>(options).map(drop)
}
