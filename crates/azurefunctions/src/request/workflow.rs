//! A request to start a workflow.

use std::fmt;
use std::time::Duration;

use agent_framework_durable::names::check_instance_id;
use serde_json::Value;

use super::{HttpRequest, body, flag, wait};
use crate::RequestError;

const TIMEOUT: &str = "timeoutSeconds";
const RUN_ID: &str = "runId";

/// A request to start a workflow. `Debug` does not show the input.
#[derive(Clone)]
#[non_exhaustive]
pub struct WorkflowCall {
    /// The input: JSON, or the text of the body when it is no JSON.
    pub input: Value,
    /// The id that the caller wants for the run.
    pub run_id: Option<String>,
    /// How long the caller waits for the end. `None`: the caller does not wait.
    pub wait: Option<Duration>,
}

impl WorkflowCall {
    /// The time without a word of the caller.
    pub const DEFAULT_WAIT: Duration = Duration::from_secs(10);
    /// The longest time. Azure closes a request over HTTP after 230 seconds.
    pub const LONGEST_WAIT: Duration = Duration::from_secs(200);

    /// Reads a request with a body of at most `limit` bytes. Without a word about it, the caller does not wait.
    ///
    /// # Errors
    ///
    /// The body is empty or too large, or a value of the query is not valid.
    pub fn read(request: &HttpRequest, limit: usize) -> Result<Self, RequestError> {
        let wait = if waits(request)? {
            Some(time_limit(request)?)
        } else {
            None
        };
        let run_id = request.query.get(RUN_ID).cloned();
        if let Some(id) = &run_id {
            check_run_id(id)?;
        }
        body::check_size(request, limit)?;
        if request.body.is_empty() {
            return Err(RequestError::new("Request body is required"));
        }
        let input = match serde_json::from_slice(&request.body) {
            Ok(input) => input,
            // A text that only looks like JSON is a text.
            Err(_) => Value::String(
                std::str::from_utf8(&request.body)
                    .map_err(|_| RequestError::new("The body must be UTF-8."))?
                    .to_owned(),
            ),
        };
        Ok(Self {
            input,
            run_id,
            wait,
        })
    }
}

impl fmt::Debug for WorkflowCall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WorkflowCall")
            .field("run_id", &self.run_id)
            .field("wait", &self.wait)
            .finish_non_exhaustive()
    }
}

/// A wrong value is an error: a caller that wants to wait would else get an answer without a result.
fn waits(request: &HttpRequest) -> Result<bool, RequestError> {
    if let Some(waits) = wait::in_header(request) {
        return Ok(waits);
    }
    let Some(value) = request.query.get(wait::NAME) else {
        return Ok(false);
    };
    flag::of_text(value)
        .ok_or_else(|| RequestError::new(format!("'{}' must be a boolean value.", wait::NAME)))
}

fn time_limit(request: &HttpRequest) -> Result<Duration, RequestError> {
    let Some(value) = request.query.get(TIMEOUT) else {
        return Ok(WorkflowCall::DEFAULT_WAIT);
    };
    let longest = WorkflowCall::LONGEST_WAIT.as_secs();
    let seconds = value.trim().parse().ok();
    let seconds = seconds.filter(|seconds| (1..=longest).contains(seconds));
    seconds.map(Duration::from_secs).ok_or_else(|| {
        RequestError::new(format!(
            "'{TIMEOUT}' must be an integer between 1 and {longest}."
        ))
    })
}

/// The rule of the scheduler, and the signs that end a part of an address.
fn check_run_id(id: &str) -> Result<(), RequestError> {
    if check_instance_id(id).is_ok() && !id.contains(['/', '\\', '#', '?']) {
        return Ok(());
    }
    Err(RequestError::new(format!(
        "'{RUN_ID}' must be 1 to 100 printable ASCII characters, must not start with '@', and must not contain '/', '\\', '#' or '?'."
    )))
}
