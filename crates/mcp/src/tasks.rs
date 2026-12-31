//! Long calls that the server runs as a task. The client asks again and again until the task ends.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{JsonMap, Result as FrameworkResult};
use serde_json::Value;

use crate::McpError;
use crate::error::wrong_setting;
use crate::link::{McpHost, McpLink, McpRequest, in_time};
use crate::questions;

/// The time between two polls when the server names none.
const DEFAULT_INTERVAL: i64 = 1000;

/// How the client follows a call that the server runs as a task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskOptions {
    /// How long the request to cancel a task may take.
    pub cancel_timeout: Duration,
    /// The shortest time between two polls that a server may ask for.
    pub min_interval: Duration,
    /// The longest time between two polls that a server may ask for.
    pub max_interval: Duration,
    /// The longest time of one task, with the time for its questions. After it the task is cancelled and the call is an error. The
    /// default is one hour.
    pub max_time: Duration,
    /// Cancels the task on the server when this program stops to wait.
    pub cancel_on_stop: bool,
    /// The most polls in a row where the server waits for an answer and asks nothing new.
    pub max_stuck_polls: u32,
    /// The most questions of one task.
    pub max_questions: usize,
}

impl Default for TaskOptions {
    fn default() -> Self {
        Self {
            cancel_timeout: Duration::from_secs(5),
            min_interval: Duration::from_millis(10),
            max_interval: Duration::from_millis(u64::from(u32::MAX) - 1),
            max_time: Duration::from_hours(1),
            cancel_on_stop: true,
            max_stuck_polls: 60,
            max_questions: 100,
        }
    }
}

impl TaskOptions {
    /// Checks the numbers.
    ///
    /// # Errors
    ///
    /// A number is zero or too large, or the shortest time is longer than the longest.
    pub fn check(&self) -> FrameworkResult<()> {
        let longest = Self::default().max_interval;
        let is_time = |time| (Duration::from_millis(1)..=longest).contains(&time);
        if !is_time(self.cancel_timeout) {
            return Err(wrong_setting(
                "cancel_timeout must be between 1 millisecond and 49 days.",
            ));
        }
        if self.min_interval.is_zero() || self.min_interval > self.max_interval {
            return Err(wrong_setting(
                "min_interval must be positive and not longer than max_interval.",
            ));
        }
        if !is_time(self.max_interval) {
            return Err(wrong_setting(
                "max_interval must be between 1 millisecond and 49 days.",
            ));
        }
        if !is_time(self.max_time) {
            return Err(wrong_setting(
                "max_time must be between 1 millisecond and 49 days.",
            ));
        }
        let (low, high) = self.range();
        if low > high {
            return Err(wrong_setting(
                "There must be a whole millisecond between min_interval and max_interval.",
            ));
        }
        if self.max_stuck_polls == 0 {
            return Err(wrong_setting("max_stuck_polls must be positive."));
        }
        if self.max_questions == 0 {
            return Err(wrong_setting("max_questions must be positive."));
        }
        Ok(())
    }

    /// The limits in whole milliseconds. The lower one is rounded up and the upper one down.
    fn range(&self) -> (i64, i64) {
        let low = self.min_interval.as_nanos().div_ceil(1_000_000);
        let high = self.max_interval.as_millis();
        let number = |millis: u128| i64::try_from(millis).unwrap_or(i64::MAX);
        (number(low), number(high))
    }
}

/// True when the result says that the server runs the call as a task.
pub(crate) fn is_task(result: &JsonMap) -> bool {
    result.get("resultType").and_then(Value::as_str) == Some("task")
}

/// The id of the task that the server started.
pub(crate) fn created(result: &JsonMap) -> Option<&str> {
    result.get("taskId")?.as_str()
}

/// Cancels the task on the server when nobody waits for it any more.
struct RemoteTask<'a> {
    link: &'a Arc<dyn McpLink>,
    id: &'a str,
    options: &'a TaskOptions,
    /// The task ended on the server.
    is_over: bool,
    /// This side found a failure. Then the task is cancelled in each case.
    has_failed: bool,
}

impl Drop for RemoteTask<'_> {
    fn drop(&mut self) {
        if self.is_over || !(self.has_failed || self.options.cancel_on_stop) {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let link = Arc::clone(self.link);
        let request = McpRequest::CancelTask {
            id: self.id.to_owned(),
        };
        let limit = self.options.cancel_timeout;
        // It is only a wish. The caller does not wait for it, and its failure must not hide the first one.
        drop(runtime.spawn(async move {
            let _ = tokio::time::timeout(limit, link.request(request)).await;
        }));
    }
}

/// Asks until the task ends. The first poll comes at once.
///
/// Each request has the time limit `limit`, and all together have the one of the options: a server can say `working` for ever.
pub(crate) async fn follow(
    link: &Arc<dyn McpLink>,
    host: &dyn McpHost,
    options: &TaskOptions,
    created: &JsonMap,
    id: &str,
    limit: Option<Duration>,
) -> Result<JsonMap, McpError> {
    let mut task = RemoteTask {
        link,
        id,
        options,
        is_over: false,
        has_failed: false,
    };
    let longest = options.max_time;
    let work = poll(&mut task, host, created, limit);
    let result = tokio::time::timeout(longest, work).await;
    let result = result.unwrap_or(Err(McpError::TaskTimedOut(longest)));
    task.has_failed = result.is_err();
    result
}

async fn poll(
    task: &mut RemoteTask<'_>,
    host: &dyn McpHost,
    created: &JsonMap,
    limit: Option<Duration>,
) -> Result<JsonMap, McpError> {
    let id = task.id;
    let options = task.options;
    let link = task.link;
    let send = |request| in_time(limit, link.request(request));
    let (low, high) = options.range();
    let mut interval = interval(created).unwrap_or(DEFAULT_INTERVAL.clamp(low, high));
    let mut asked: HashSet<String> = HashSet::new();
    let mut stuck = 0;
    let mut is_first = true;
    loop {
        if !is_first {
            if !(low..=high).contains(&interval) {
                return Err(McpError::Other(format!(
                    "Task '{id}' returned an unusable pollIntervalMs of {interval}. The configured range is {low} \
                     through {high} milliseconds."
                )));
            }
            tokio::time::sleep(Duration::from_millis(interval.unsigned_abs())).await;
        }
        is_first = false;
        let mut state = send(McpRequest::GetTask { id: id.to_owned() }).await?;
        interval = self::interval(&state).unwrap_or(interval);
        match state.get("status").and_then(Value::as_str) {
            Some("completed") => {
                task.is_over = true;
                return match state.remove("result") {
                    Some(Value::Object(result)) => Ok(result),
                    _ => Err(McpError::Other(format!(
                        "Task '{id}' ended without a result."
                    ))),
                };
            }
            Some("failed") => {
                task.is_over = true;
                let error = state.get("error").cloned().unwrap_or_default();
                return Err(McpError::Other(format!("Task '{id}' failed: {error}")));
            }
            Some("cancelled") => {
                task.is_over = true;
                let text = format!("Task '{id}' was cancelled by the server.");
                return Err(McpError::Other(text));
            }
            Some("working") => stuck = 0,
            Some("input_required") => {
                let mut questions = match state.remove("inputRequests") {
                    Some(Value::Object(questions)) => questions,
                    _ => JsonMap::new(),
                };
                questions.retain(|key, _| !asked.contains(key));
                if asked.len() + questions.len() > options.max_questions {
                    return Err(McpError::Other(format!(
                        "Task '{id}' exceeded the limit of {} unique input requests.",
                        options.max_questions
                    )));
                }
                if questions.is_empty() {
                    stuck += 1;
                    if stuck >= options.max_stuck_polls {
                        return Err(McpError::Other(format!(
                            "Task '{id}' has remained in 'input_required' for {stuck} consecutive polls without \
                             publishing new input requests after all previously requested inputs were resolved."
                        )));
                    }
                    continue;
                }
                stuck = 0;
                asked.extend(questions.keys().cloned());
                let responses = questions::answer(host, questions).await?;
                let id = id.to_owned();
                send(McpRequest::UpdateTask { id, responses }).await?;
            }
            other => {
                let other = other.unwrap_or_default();
                let text = format!("Unexpected task status '{other}' for task '{id}'.");
                return Err(McpError::Other(text));
            }
        }
    }
}

/// The time between two polls that the server names. It can be negative, and then it is an error of the server.
fn interval(state: &JsonMap) -> Option<i64> {
    let millis = state.get("pollIntervalMs")?;
    let too_long = || millis.as_u64().map(|_| i64::MAX);
    millis.as_i64().or_else(too_long)
}
