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
const REQUEST_DOMAIN: &str = "dafx/request/v1/";
/// Begins each name that is made from a hash.
const MADE: &str = "dafxrq_v1_";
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
    made(ANSWER_DOMAIN, request)
}

fn made(domain: &str, text: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(domain);
    hash.update(text.as_bytes());
    format!("{MADE}{}", hex(&hash.finalize()))
}

/// The id under which a client sees a request that a program asked with the id `request`.
///
/// It is the same id for almost each request. A `~` counts double, so no id of a program looks like a path to an inner workflow. An id
/// with more than 100 bytes, or with the begin of a name that [`answer_event_name`] makes, becomes a hash. So two requests never have
/// one address, and a long id takes no place from the other requests in the status.
#[must_use]
pub fn public_request_id(request: &str) -> String {
    let start = request.get(..MADE.len());
    let is_reserved = start.is_some_and(|start| start.eq_ignore_ascii_case(MADE));
    let public = request.replace(REQUEST_SEPARATOR, "~~");
    if is_reserved || public.len() > MAX_EVENT_NAME {
        return made(REQUEST_DOMAIN, request);
    }
    public
}

/// Puts one step before the id of a request: `<executor>~<ordinal>~<request>`. The request is the one that a client of the inner workflow
/// sees, see [`public_request_id`].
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
/// The number must be in its normal form, so that only one path leads to a request. An id of [`public_request_id`] is never a path.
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
