//! Collections of vectors in containers of Azure Cosmos DB.

mod collection;
mod filter;
mod names;
mod policy;
mod ready;
mod record;
mod schema;
mod search;
mod settings;
mod store;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::read_options;
use serde::Deserialize;

pub use settings::CosmosSettings;
pub use store::CosmosStore;

use crate::{CosmosError, CosmosErrorKind};

/// The name of the store in messages.
const STORE: &str = "Cosmos";

fn wrong<T>(text: impl Into<String>) -> Result<T> {
    Err(Error::new(ErrorKind::InvalidValue, text))
}

fn unsupported<T>(text: impl Into<String>) -> Result<T> {
    Err(Error::new(ErrorKind::Unsupported, text))
}

/// A failure of the service, as each vector store says it. [`Error::downcast_ref`] finds the error of this crate in it.
fn failed(error: CosmosError) -> Error {
    let text = error.to_string();
    failed_with(text, error)
}

fn failed_with(text: String, error: CosmosError) -> Error {
    let kind = match error.kind() {
        CosmosErrorKind::Refused => ErrorKind::IntegrationInvalidAuth,
        _ => ErrorKind::Integration,
    };
    Error::new(kind, text).with_source(error)
}

fn invalid(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::IntegrationInvalidResponse, text)
}

/// For an operation that has no options.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct None {}

fn no_options(options: &JsonMap) -> Result<()> {
    read_options::<None>(options).map(drop)
}
