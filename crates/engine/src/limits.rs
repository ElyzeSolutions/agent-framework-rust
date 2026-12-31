//! When the model must answer without tools.

use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{CallPurpose, FinalReason, RunLimits, ToolMode};

use crate::run::Run;

/// Checks the limits of a run.
pub(crate) fn validate(limits: &RunLimits) -> Result<()> {
    let wrong = |text| Err(Error::new(ErrorKind::InvalidValue, text));
    if limits.model_calls == 0 {
        return wrong("The limit `model_calls` must be at least 1.");
    }
    if limits.time == Some(Duration::ZERO) {
        return wrong("The limit `time` must be greater than 0.");
    }
    Ok(())
}

impl Run {
    /// Looks at all limits except the one of the model calls. A limit that is reached stays reached.
    ///
    /// It never stops work that has started: the last batch runs to its end, and the next model call has no tools.
    pub(crate) fn check_limits(&mut self) {
        if self.limit.is_some() {
            return;
        }
        let limits = &self.setup.limits;
        let calls = self.budget.tool_calls;
        let time = self.budget.elapsed(&*self.setup.config.clock);
        let has_too_many_errors =
            self.failed_batches > 0 && self.failed_batches >= limits.failed_batches;
        let reason = if limits.time.is_some_and(|limit| time >= limit) {
            FinalReason::Time
        } else if has_too_many_errors {
            FinalReason::Errors
        } else if limits.tool_calls.is_some_and(|limit| calls >= limit.get()) {
            FinalReason::ToolCalls
        } else if let Some(reason) = self.setup.control.requested() {
            reason
        } else {
            return;
        };
        // Safe in a log: `reason` is a word of this crate.
        tracing::info!(?reason, calls, "a limit of the run is reached");
        self.limit = Some(reason);
        self.budget.is_truncated = true;
    }

    /// True when the caller or a limit has turned the tools off.
    pub(crate) fn has_no_tool_choice(&self) -> bool {
        let choice = self.options.tool_choice.as_ref();
        self.limit.is_some() || choice.is_some_and(|choice| choice.mode() == ToolMode::None)
    }

    /// Why the run calls the model now. It counts the call.
    pub(crate) fn next_purpose(&mut self) -> CallPurpose {
        let is_over = self.budget.model_calls >= self.setup.limits.model_calls;
        if is_over {
            // This call is the one after the limit, so it does not count.
            return CallPurpose::Final(self.limit.unwrap_or(FinalReason::ModelCalls));
        }
        self.budget.model_calls += 1;
        self.purpose_now(CallPurpose::Turn)
    }

    /// What a call is for, when a limit can have been reached before its request was sent.
    pub(crate) fn purpose_now(&self, purpose: CallPurpose) -> CallPurpose {
        match (purpose, self.limit) {
            (CallPurpose::Turn, Some(reason)) => CallPurpose::Final(reason),
            _ => purpose,
        }
    }

    /// The time was over before the request of a turn was sent, so the call became the last one.
    pub(crate) fn end_time(&mut self) {
        self.limit.get_or_insert(FinalReason::Time);
        self.budget.is_truncated = true;
    }
}
