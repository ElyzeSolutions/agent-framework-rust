//! Tests of the comparison itself. They need no Python: a small runner in Rust sends again what Python sent.

// `cfg(test)` tells clippy that the helpers of these modules are test code too.
#[cfg(test)]
mod client;
#[cfg(test)]
mod command;
#[cfg(test)]
mod files;
#[cfg(test)]
mod recorded;
#[cfg(test)]
mod replay;
#[cfg(test)]
mod server;
#[cfg(test)]
mod stop;

use std::path::Path;

use versus::Store;

/// The scenarios and results of this package.
fn store() -> Store {
    Store::new(Path::new(env!("CARGO_MANIFEST_DIR")))
}
