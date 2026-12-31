//! The counters of a run, and the form in which they wait in a session.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use agent_framework_core::types::JsonMap;
use agent_framework_core::{Clock, Session, keys};
use serde_json::Value;

/// What a run has used. After a pause the next run goes on with it.
#[derive(Debug, Clone)]
pub(crate) struct Budget {
    /// Tool calls that ran.
    pub(crate) tool_calls: u32,
    /// Model calls that could use tools.
    pub(crate) model_calls: u32,
    /// A limit turned the tools off.
    pub(crate) is_truncated: bool,
    /// The time before this run, with the pause.
    used: Duration,
    /// The start of this run.
    started: Instant,
    /// Parts of the saved form that belong to somebody else.
    other: JsonMap,
}

const TOOL_CALLS: &str = "total_function_calls";
const MODEL_CALLS: &str = "attempt_count";
const TRUNCATED: &str = "truncated";
const ELAPSED: &str = "elapsed_seconds";
const PAUSED_AT: &str = "paused_at";
/// The monotonic clock of a Python process. It has no meaning here.
const START_TIME: &str = "start_time";

impl Budget {
    pub(crate) fn new(clock: &dyn Clock) -> Self {
        Self::from_saved(JsonMap::new(), clock)
    }

    /// The counters that wait in the session, or new ones. A number that is missing or wrong counts as 0.
    pub(crate) fn of_session(session: Option<&Session>, clock: &dyn Clock) -> Self {
        let saved = session.and_then(|session| session.get::<Value>(keys::BUDGET).ok().flatten());
        match saved {
            Some(Value::Object(saved)) => Self::from_saved(saved, clock),
            _ => Self::new(clock),
        }
    }

    /// Reads the saved form.
    pub(crate) fn from_saved(mut saved: JsonMap, clock: &dyn Clock) -> Self {
        let mut count = |name: &str| {
            let count = saved.remove(name).as_ref().and_then(Value::as_u64);
            u32::try_from(count.unwrap_or(0)).unwrap_or(u32::MAX)
        };
        let (tool_calls, model_calls) = (count(TOOL_CALLS), count(MODEL_CALLS));
        let is_truncated = saved.remove(TRUNCATED) == Some(Value::Bool(true));
        let mut seconds = |name: &str| {
            let value = saved.remove(name).as_ref().and_then(Value::as_f64);
            value.and_then(|value| Duration::try_from_secs_f64(value).ok())
        };
        let (used, paused_at) = (seconds(ELAPSED), seconds(PAUSED_AT));
        let pause = paused_at.map(|paused_at| since_epoch(clock).saturating_sub(paused_at));
        let elapsed = used
            .unwrap_or_default()
            .saturating_add(pause.unwrap_or_default());
        saved.remove(START_TIME);
        Self {
            tool_calls,
            model_calls,
            is_truncated,
            used: elapsed,
            started: clock.now(),
            other: saved,
        }
    }

    /// The saved form. It has no time of this process, so another process can go on with it.
    pub(crate) fn to_saved(&self, clock: &dyn Clock) -> JsonMap {
        let mut saved = self.other.clone();
        let mut set = |name: &str, value: Value| saved.insert(name.to_owned(), value);
        set(TOOL_CALLS, self.tool_calls.into());
        set(MODEL_CALLS, self.model_calls.into());
        if self.is_truncated {
            set(TRUNCATED, true.into());
        }
        set(ELAPSED, self.elapsed(clock).as_secs_f64().into());
        set(PAUSED_AT, since_epoch(clock).as_secs_f64().into());
        saved
    }

    /// The time that the run has used, with its pauses.
    pub(crate) fn elapsed(&self, clock: &dyn Clock) -> Duration {
        let now = clock.now().saturating_duration_since(self.started);
        self.used.saturating_add(now)
    }

    /// The time when a run with this limit must end.
    pub(crate) fn deadline(&self, limit: Duration) -> Option<Instant> {
        self.started.checked_add(limit.saturating_sub(self.used))
    }
}

fn since_epoch(clock: &dyn Clock) -> Duration {
    let now: SystemTime = clock.wall();
    now.duration_since(UNIX_EPOCH).unwrap_or_default()
}
