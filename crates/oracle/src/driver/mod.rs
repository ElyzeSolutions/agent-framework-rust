//! The crate `oracledb` as the driver.

mod error;
mod value;

use agent_framework_sql::{Row, SqlValue, Statement};
use agent_framework_types::Result;
use oracledb::{Config, ToDbValue};

pub use error::OracleError;

use crate::connection::Connection;
use crate::login::Login;
use error::failed;
use value::{of_columns, of_statement, read};

/// Opens a connection.
pub(crate) fn open(login: &Login) -> Result<Box<dyn Connection>> {
    let mut config = Config::default().set_transport_connect_timeout(Some(login.connect_timeout));
    if let Some(folder) = &login.config_dir {
        config = config.set_config_dir(folder);
    }
    if let Some(folder) = &login.wallet_location {
        config = config.set_wallet_location(folder);
    }
    if let Some(password) = &login.wallet_password {
        config = config.set_wallet_password(password.expose());
    }
    if let (Some(user), Some(password)) = (&login.user, &login.password) {
        config = config.set_credentials(user.expose(), password.expose());
    }
    if let Some(token) = &login.access_token {
        config = match &token.private_key {
            Some(key) => config.set_token_and_private_key(token.token.expose(), key.expose()),
            None => config.set_token(token.token.expose()),
        };
    }
    // The folder of the names must be there before the address is read.
    if let Some(dsn) = &login.dsn {
        config = config.set_connect_string(dsn.expose()).map_err(failed)?;
    }
    let connection = oracledb::connect(config).map_err(failed)?;
    connection
        .set_call_timeout(login.query_timeout)
        .map_err(failed)?;
    Ok(Box::new(connection))
}

impl Connection for oracledb::Connection {
    fn run(&mut self, statement: &Statement) -> Result<Vec<Row>> {
        let values = of_statement(&statement.values)?;
        let names: Vec<_> = (1..=values.len())
            .map(|number| number.to_string())
            .collect();
        let values: Vec<_> = names
            .iter()
            .zip(&values)
            .map(|(name, value)| (name.as_str(), value.as_ref()))
            .collect();
        if !statement.text.starts_with("SELECT") {
            self.execute_named(&statement.text, &values)
                .map_err(failed)?;
            return Ok(Vec::new());
        }
        let rows = self.query_named(&statement.text, &values).map_err(failed)?;
        rows.map(|row| read(&row.map_err(failed)?)).collect()
    }

    fn run_many(&mut self, text: &str, values: &[Vec<SqlValue>]) -> Result<()> {
        let rows = of_columns(values)?;
        let rows: Vec<Vec<&dyn ToDbValue>> = rows
            .iter()
            .map(|row| row.iter().map(AsRef::as_ref).collect())
            .collect();
        let rows: Vec<_> = rows.iter().map(Vec::as_slice).collect();
        self.execute_batch(text, rows.as_slice())
            .map(drop)
            .map_err(failed)
    }

    fn commit(&mut self) -> Result<()> {
        Self::commit(self).map_err(failed)
    }

    fn rollback(&mut self) -> Result<()> {
        Self::rollback(self).map_err(failed)
    }
}
