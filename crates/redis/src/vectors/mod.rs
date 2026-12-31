//! Collections of vectors with Redis Search.

mod collection;
mod filter;
mod names;
mod record;
mod schema;
mod search;
mod store;

use agent_framework_types::{Error, ErrorKind, Result};

pub use store::RedisStore;

/// The name of the store in messages.
const STORE: &str = "Redis";
/// So many records go in one step, so that other commands of the server do not wait for a long time.
const RECORDS_AT_ONCE: usize = 100;

fn unsupported<T>(text: impl Into<String>) -> Result<T> {
    Err(Error::new(ErrorKind::Unsupported, text))
}

fn invalid<T>(text: impl Into<String>) -> Result<T> {
    Err(Error::new(ErrorKind::IntegrationInvalidResponse, text))
}
