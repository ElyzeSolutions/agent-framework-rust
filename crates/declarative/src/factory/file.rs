//! Reads a YAML file.

use std::io::{ErrorKind as IoKind, Read as _};
use std::path::Path;

use agent_framework_core::types::{Error, ErrorKind, Result};

use crate::yaml::MAX_BYTES;

/// Reads a file of the program without blocking the other tasks. A file above the limit of a YAML text is not read to its end.
pub(crate) async fn read_yaml(path: &Path, not_found: &'static str) -> Result<String> {
    let path = path.to_owned();
    let read = tokio::task::spawn_blocking(move || read(&path, not_found));
    read.await.map_err(Error::other)?
}

fn read(path: &Path, not_found: &str) -> Result<String> {
    let fail = |error: std::io::Error| {
        let path = path.display();
        let text = match error.kind() {
            IoKind::NotFound => format!("{not_found}: {path}"),
            _ => format!("The YAML file {path} cannot be read: {error}"),
        };
        Error::new(ErrorKind::Agent, text).with_source(error)
    };
    let file = std::fs::File::open(path).map_err(fail)?;
    let limit = u64::try_from(MAX_BYTES).unwrap_or(u64::MAX);
    let mut text = String::new();
    let mut file = file.take(limit.saturating_add(1));
    file.read_to_string(&mut text).map_err(fail)?;
    Ok(text)
}
