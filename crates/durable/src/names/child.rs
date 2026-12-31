//! Names of a workflow inside of a workflow.

use agent_framework_core::types::Result;
use sha2::{Digest, Sha256};

use super::check_executor_id;
use crate::invalid;
use crate::state::hex;

/// Stands between the parts of a request path. It is safe in an address, and no executor id can have it.
pub const REQUEST_SEPARATOR: char = '~';

const DOMAIN: &str = "dafx/subworkflow-instance/v1";
const ANSWER_DOMAIN: &str = "dafx/answer-event/v1/";
const MAX_EVENT_NAME: usize = 100;

/// The instance id of the workflow that `executor` started as number `ordinal`.
///
/// It is the same at each replay and in each language, and it has 74 characters for any depth. The length stands before each part,
/// so two different places never give the same id. It proves nothing about rights.
///
/// # Errors
///
/// The parent is empty, or the executor id is not allowed.
pub fn child_instance_id(parent: &str, executor: &str, ordinal: u64) -> Result<String> {
    if parent.is_empty() {
        return Err(invalid("Parent instance ID must be a non-empty string."));
    }
    check_executor_id(executor)?;
    let mut hash = Sha256::new();
    for part in [DOMAIN, parent, executor, &ordinal.to_string()] {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part.as_bytes());
    }
    Ok(format!("dafxsw_v1_{}", hex(&hash.finalize())))
}

/// True when the scheduler takes an event with this name.
pub(crate) fn is_event_name(name: &str) -> bool {
    let is_plain = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.:+".contains(&byte);
    name.len() <= MAX_EVENT_NAME && name.bytes().all(is_plain)
}

/// The name of the event that brings the answer to a request.
///
/// The Durable Task Scheduler takes only names with at most 100 letters, digits and `-`, `_`, `.`, `:`, `+`. A request with another id
/// gets a name made from its hash, so each request can have an answer.
#[must_use]
pub fn answer_event_name(request: &str) -> String {
    if is_event_name(request) {
        return request.to_owned();
    }
    let mut hash = Sha256::new();
    hash.update(ANSWER_DOMAIN);
    hash.update(request.as_bytes());
    format!("dafxrq_v1_{}", hex(&hash.finalize()))
}

/// Puts one step before the id of a request: `<executor>~<ordinal>~<request>`.
#[must_use]
pub fn qualify_request_id(executor: &str, ordinal: u64, request: &str) -> String {
    format!("{executor}{REQUEST_SEPARATOR}{ordinal}{REQUEST_SEPARATOR}{request}")
}

/// The first step of a request path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct RequestHop<'a> {
    /// The executor that started the inner workflow.
    pub executor: &'a str,
    /// Which one of its inner workflows.
    pub ordinal: u64,
    /// The id of the request in the inner workflow. It can have more steps.
    pub request: &'a str,
}

/// Takes the first step off a request path. `None` means that the request belongs to this workflow.
///
/// The number must be in its normal form, so that only one path leads to a request.
#[must_use]
pub fn split_request_id(id: &str) -> Option<RequestHop<'_>> {
    let mut parts = id.splitn(3, REQUEST_SEPARATOR);
    let (executor, number, request) = (parts.next()?, parts.next()?, parts.next()?);
    let ordinal: u64 = number.parse().ok()?;
    (ordinal.to_string() == number).then_some(RequestHop {
        executor,
        ordinal,
        request,
    })
}
