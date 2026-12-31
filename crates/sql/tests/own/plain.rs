//! A dialect without surprises, and a collection on the fake database.

use agent_framework_sql::testing::FakeDatabase;
use agent_framework_sql::{Column, Dialect, Scored, Slot, SqlStore, Statement, Step, Table};
use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::store::Capabilities;
use agent_framework_vectors::{Collection, Definition, Field, FieldType, VectorField};
use serde_json::Value;
use std::sync::Arc;

pub struct Plain;

impl Dialect for Plain {
    fn name(&self) -> &'static str {
        "Plain"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities::new("Plain").auto_key_types([FieldType::Integer])
    }

    fn check(&self, _: &Definition) -> Result<()> {
        Ok(())
    }

    fn quote(&self, name: &str) -> Result<String> {
        if name.contains('\0') {
            return Err(Error::new(ErrorKind::InvalidValue, "No NUL in a name."));
        }
        Ok(format!("\"{}\"", name.replace('"', "\"\"")))
    }

    fn placeholder(&self, number: usize, _: Slot<'_>) -> String {
        format!("${number}")
    }

    fn max_parameters(&self) -> usize {
        50
    }

    fn max_keys(&self) -> usize {
        3
    }

    fn has_equality(&self, _: &FieldType) -> bool {
        true
    }

    fn has_order(&self, ty: &FieldType) -> bool {
        !matches!(ty, FieldType::Bool)
    }

    fn can_sort(&self, ty: &FieldType) -> bool {
        !matches!(ty, FieldType::Json)
    }

    fn has_item(&self, column: &str, parameter: &str) -> Option<String> {
        Some(format!("HAS({column}, {parameter})"))
    }

    fn create(&self, table: &Table, _: &JsonMap) -> Result<Vec<Step>> {
        let create = Statement::new(format!("CREATE TABLE {}", table.text));
        let check = Statement::new("CHECK");
        Ok(vec![Step::run(create), Step::check(check, "Not ready.")])
    }

    fn find_table(&self, name: &str) -> Statement {
        Statement::new("FIND $1").value(name)
    }

    fn list_tables(&self) -> Statement {
        Statement::new("LIST")
    }

    fn score(&self, table: &Table, column: &Column, _: &VectorField, parameter: &str) -> Scored {
        let distance = format!("DISTANCE(t.{}, {parameter})", column.text);
        Scored {
            from: format!("{} t", table.text),
            is_number: format!("{distance} < 'inf'"),
            distance,
        }
    }
}

pub fn definition() -> Definition {
    Definition::new([
        Field::key("id", FieldType::Integer).auto_generated(),
        Field::data("text", FieldType::Text),
        Field::data("size", FieldType::Integer),
        Field::data("part", FieldType::Float),
        Field::data("ready", FieldType::Bool),
        Field::data("tags", FieldType::list_of(FieldType::Text)),
        Field::data("days", FieldType::list_of(FieldType::Date)),
        Field::vector("vector", 2),
    ])
    .unwrap()
}

pub fn store(database: &FakeDatabase) -> SqlStore {
    SqlStore::new(Plain, Arc::new(database.clone()))
}

pub fn notes(database: &FakeDatabase) -> Collection<Value> {
    Collection::open(&store(database), "notes", definition()).unwrap()
}
