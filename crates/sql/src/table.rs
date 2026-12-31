//! A table with its columns.

use std::sync::Arc;

use agent_framework_types::Result;
use agent_framework_vectors::{Definition, Field};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::dialect::Dialect;

/// A column.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Column {
    /// The field of the record.
    pub field: Field,
    /// The quoted name.
    pub text: String,
}

/// A table with its columns, all names quoted.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Table {
    /// The name as the program wrote it.
    pub name: String,
    /// The quoted name, with its schema when the database has one.
    pub text: String,
    /// The definition of the records.
    pub definition: Arc<Definition>,
    /// All columns, in the order of the definition.
    pub columns: Vec<Column>,
    /// The column of the key.
    pub key: Column,
}

impl Table {
    pub(crate) fn new(
        name: &str,
        definition: Arc<Definition>,
        dialect: &dyn Dialect,
    ) -> Result<Self> {
        let column = |field: &Field| {
            Ok(Column {
                field: field.clone(),
                text: dialect.quote(field.storage_name())?,
            })
        };
        Ok(Self {
            name: name.to_owned(),
            text: dialect.table(name)?,
            columns: definition
                .fields()
                .iter()
                .map(column)
                .collect::<Result<_>>()?,
            key: column(definition.key())?,
            definition,
        })
    }

    /// The columns without the key.
    pub fn others(&self) -> impl Iterator<Item = &Column> {
        self.columns.iter().filter(|column| !column.field.is_key())
    }

    /// The columns of an answer.
    pub(crate) fn selected(&self, include_vectors: bool) -> Vec<&Column> {
        let is_wanted = |column: &&Column| include_vectors || column.field.as_vector().is_none();
        self.columns.iter().filter(is_wanted).collect()
    }
}

/// A short name for something that belongs to these names, for example an index of a column. It is the same each time, and as in Python.
///
/// It has the prefix and 32 signs, so it fits into each database. The names in it can be longer than that.
#[must_use]
pub fn short_name(prefix: &str, names: &[&str]) -> String {
    let digest = Sha256::digest(names.join("\0"));
    // The first half of the digest, as hexadecimal digits.
    let half = digest.first_chunk().copied().unwrap_or_default();
    format!("{prefix}{}", Uuid::from_bytes(half).simple())
}
