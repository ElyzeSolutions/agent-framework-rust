//! Tests with the switch for private data, and with variables of the process.

use std::process::Command;

use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::{Environment, Settings, Values};

/// The values of a run that may tell private data, also in its log lines.
///
/// # Panics
///
/// Never: the settings are fixed.
#[expect(clippy::expect_used, reason = "only tests call this")]
#[must_use]
pub fn sensitive_values() -> Values {
    let environment = Environment::empty().with("ENABLE_SENSITIVE_DATA", "true");
    let telemetry = Telemetry::new(&Settings::new("").with_environment(environment));
    Values::new().with(telemetry.expect("the settings are fixed"))
}

/// Runs a test again in a process that has these variables. It is `true` in that process, and only there the test does its work.
///
/// `test` is the name with its modules, as `cargo test` shows it.
///
/// # Panics
///
/// The test failed in that process.
#[expect(clippy::expect_used, reason = "only tests call this")]
#[must_use]
pub fn in_another_process(test: &str, variables: &[(&str, &str)]) -> bool {
    let child = "AF_TEST_CHILD";
    if std::env::var_os(child).is_some() {
        return true;
    }
    let program = std::env::current_exe().expect("a test has a file");
    let done = Command::new(program)
        .args(["--exact", test])
        .env(child, "1")
        .envs(variables.iter().copied())
        .output()
        .expect("the file of a test starts");
    let text = String::from_utf8_lossy(&done.stdout);
    assert!(done.status.success() && text.contains("1 passed"), "{text}");
    false
}
