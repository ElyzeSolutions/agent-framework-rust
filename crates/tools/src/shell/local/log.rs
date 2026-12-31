//! The log lines of the local shell. They never have the command, its output or the reason of the policy in them.

use std::time::Duration;

use tracing::Level;

use crate::shell::{ShellDecision, ShellError, ShellResult};

const TARGET: &str = "agent_framework.tools.shell";

pub(super) fn policy(decision: &ShellDecision) {
    let (decision, denial_reason) = if decision.is_allowed() {
        ("allow", None)
    } else {
        ("deny", Some("policy_denied"))
    };
    // Safe in a log: `denial_reason` is a word of this function.
    tracing::info!(target: TARGET, policy_decision = decision, denial_reason, "shell.policy");
}

/// One command that runs. It writes one line in every case, also when its future is dropped.
pub(super) struct Execution {
    pub(super) enabled: bool,
    /// Where the command started, when that is sure.
    pub(super) workdir: Option<String>,
    finished: bool,
}

impl Execution {
    pub(super) fn new() -> Self {
        Self {
            enabled: tracing::enabled!(target: TARGET, Level::INFO),
            workdir: None,
            finished: false,
        }
    }

    pub(super) fn finish(mut self, result: &Result<ShellResult, ShellError>) {
        let outcome = match result {
            Ok(result) if result.timed_out => "timeout",
            Ok(result) if result.exit_code == 0 => "success",
            Ok(_) => "failure",
            Err(_) => "exception",
        };
        self.write(outcome, result.as_ref().map_err(Some));
        self.finished = true;
    }

    fn write(&self, outcome: &str, result: Result<&ShellResult, Option<&ShellError>>) {
        if !self.enabled {
            return;
        }
        let error_type = result.err().flatten().map(ShellError::name);
        let result = result.ok();
        // Safe in a log: `map` gives numbers, and `workdir` is a folder that the program chose.
        tracing::info!(
            target: TARGET,
            outcome,
            exit_code = result.map(|result| result.exit_code),
            timed_out = result.is_some_and(|result| result.timed_out),
            duration_ms = result.map(|result| milliseconds(result.duration)),
            error_type,
            workdir = self.workdir.as_deref(),
            "shell.execution"
        );
    }
}

impl Drop for Execution {
    fn drop(&mut self) {
        if !self.finished {
            self.write("cancelled", Err(None));
        }
    }
}

fn milliseconds(time: Duration) -> u64 {
    u64::try_from(time.as_millis()).unwrap_or(u64::MAX)
}
