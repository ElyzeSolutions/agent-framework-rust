//! The check of `type` in JSON.

use crate::{Error, ErrorKind, Result};

/// Refuses JSON of another type. JSON without a `type` is accepted.
pub(crate) fn check_type(expected: &str, found: Option<&str>) -> Result<()> {
    match found {
        Some(found) if found != expected => {
            let message = format!("Type mismatch: expected '{expected}', got '{found}'");
            Err(Error::new(ErrorKind::InvalidValue, message))
        }
        _ => Ok(()),
    }
}
