//! Whether the caller waits for the answer of an agent.

use agent_framework_core::types::JsonMap;

use super::{HttpRequest, flag};
use crate::RequestError;

/// The header has the first word.
pub(super) const HEADER: &str = "x-ms-wait-for-response";
pub(super) const NAME: &str = "waitForResponse";
/// The name of older callers.
pub(super) const OLD_NAME: &str = "wait_for_response";

/// The header, then the query, then the body. A value that is neither yes nor no counts as none. Both names in one place must agree,
/// also when another place decides.
pub(super) fn read(request: &HttpRequest, fields: &JsonMap) -> Result<Option<bool>, RequestError> {
    let of_query = |name| {
        let value = request.query.get(name);
        value.and_then(|value| flag::of_text(value))
    };
    let query = one_of(of_query(NAME), of_query(OLD_NAME), "query string")?;
    let of_body = |name| fields.get(name).and_then(flag::of_json);
    let body = one_of(of_body(NAME), of_body(OLD_NAME), "request body")?;
    Ok(in_header(request).or(query).or(body))
}

pub(super) fn in_header(request: &HttpRequest) -> Option<bool> {
    request.header(HEADER).and_then(flag::of_text)
}

fn one_of(new: Option<bool>, old: Option<bool>, place: &str) -> Result<Option<bool>, RequestError> {
    match (new, old) {
        (Some(new), Some(old)) if new != old => Err(RequestError::new(format!(
            "{NAME} and {OLD_NAME} specified in the {place} must match."
        ))),
        _ => Ok(new.or(old)),
    }
}
