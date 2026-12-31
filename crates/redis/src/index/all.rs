//! What only the vector store does with indexes.

use redis::{Value, cmd};

use super::info::drop_index;
use crate::RedisConnection;
use crate::error::Failure;

/// Gives the names as bytes. Without it the server gives texts, and the driver refuses all of them when one name is not UTF-8.
const NAMES_AS_BYTES: &str = "local names = redis.call('FT._LIST') for i, name in ipairs(names) do names[i] = type(name) == 'table' and name.ok or name end return names";

/// The names of all indexes of the server, also the ones of others.
pub(crate) async fn all_indexes(connection: &RedisConnection) -> Result<Vec<Vec<u8>>, Failure> {
    // An answer that the driver cannot read closes the connection, so no other command goes over this one.
    let names: Result<Vec<Value>, Failure> = connection.ask_alone(&cmd("FT._LIST")).await;
    match names {
        Ok(names) => Ok(names.into_iter().filter_map(name).collect()),
        Err(failure) if failure.is_unreadable() => {
            let mut script = cmd("EVAL");
            connection.ask(script.arg(NAMES_AS_BYTES).arg(0)).await
        }
        Err(failure) => Err(failure),
    }
}

fn name(name: Value) -> Option<Vec<u8>> {
    match name {
        Value::BulkString(name) => Some(name),
        Value::SimpleString(name) => Some(name.into_bytes()),
        _ => None,
    }
}

/// Deletes an index with its records.
pub(crate) async fn delete(connection: &RedisConnection, index: &str) -> Result<(), Failure> {
    let mut command = cmd("FT.DROPINDEX");
    drop_index(connection, index, command.arg(index).arg("DD")).await
}
