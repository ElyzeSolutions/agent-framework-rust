//! The crate `duckdb` as the driver.

mod error;
mod value;

use std::error::Error as StdError;

use agent_framework_core::Secret;
use agent_framework_sql::{Row, Statement};
use agent_framework_types::Result;

pub use error::DatabaseError;

use crate::connection::{Config, Connection};
use error::failed;
use value::{Parameter, read};

/// Opens the database at this address.
pub(crate) fn open(
    address: &Secret,
    config: &Config,
) -> Result<Box<dyn Connection>, Box<dyn StdError + Send + Sync>> {
    let mut options = duckdb::Config::default();
    for (name, value) in config {
        options = options.with(name, value.expose())?;
    }
    let connection = duckdb::Connection::open_with_flags(address.expose(), options)?;
    Ok(Box::new(connection))
}

impl Connection for duckdb::Connection {
    fn run(&mut self, statement: &Statement) -> Result<Vec<Row>> {
        // A write runs the same text once for each record.
        let mut prepared = self.prepare_cached(&statement.text).map_err(failed)?;
        let values = statement.values.iter().map(Parameter);
        let mut found = prepared
            .query(duckdb::params_from_iter(values))
            .map_err(failed)?;
        let mut rows = Vec::new();
        while let Some(row) = found.next().map_err(failed)? {
            let columns = 0..row.as_ref().column_count();
            let values = columns.map(|column| read(row.get_ref(column).map_err(failed)?));
            rows.push(values.collect::<Result<Row>>()?);
        }
        Ok(rows)
    }
}
