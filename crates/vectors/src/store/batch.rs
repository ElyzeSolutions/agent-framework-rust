//! What a store says when it wrote only a part of a batch.

use agent_framework_types::Error;

/// A part of the records was written before this error. The caller must know it, because these records stay.
///
/// Without a written record the error stays as it is.
#[must_use]
pub fn partly_written(error: Error, written: usize, count: usize) -> Error {
    if written == 0 {
        return error;
    }
    let message = format!(
        "{} The store had written {written} of {count} records before.",
        error.message()
    );
    Error::new(error.kind(), message).with_source(error)
}
