//! A setting that makes no sense is refused before a run.

use std::num::NonZeroU32;
use std::time::Duration;

use agent_framework_core::RunLimits;
use agent_framework_core::types::ErrorKind;
use agent_framework_engine::LoopConfig;

/// The text of the error, or nothing when the settings are right.
fn problem(change: impl FnOnce(&mut RunLimits)) -> Option<String> {
    let mut config = LoopConfig::default();
    change(&mut config.limits);
    let error = config.validate().err()?;
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    Some(error.message().to_owned())
}

#[test]
fn test_function_invocation_config_validation_max_iterations() {
    assert_eq!(problem(|limits| limits.model_calls = 1), None);
    assert_eq!(problem(|limits| limits.model_calls = 100), None);
    let text = problem(|limits| limits.model_calls = 0).unwrap();
    assert!(text.contains("must be at least 1"), "{text}");
}

#[test]
fn test_function_invocation_config_validation_max_consecutive_errors() {
    // The type has no negative number.
    assert_eq!(problem(|limits| limits.failed_batches = 0), None);
    assert_eq!(problem(|limits| limits.failed_batches = 5), None);
}

#[test]
fn test_function_invocation_config_validation_max_function_calls() {
    assert_eq!(LoopConfig::default().limits.tool_calls, None);
    assert_eq!(
        problem(|limits| limits.tool_calls = NonZeroU32::new(1)),
        None
    );
    assert_eq!(
        problem(|limits| limits.tool_calls = NonZeroU32::new(100)),
        None
    );
    // The type has no 0.
    assert_eq!(NonZeroU32::new(0), None);
}

#[test]
fn test_normalize_rejects_non_positive_max_duration_seconds() {
    let text = problem(|limits| limits.time = Some(Duration::ZERO)).unwrap();
    assert!(text.contains("must be greater than 0"), "{text}");
    assert_eq!(problem(|limits| limits.time = None), None);
    assert_eq!(
        problem(|limits| limits.time = Some(Duration::from_secs(30))),
        None
    );
}

#[test]
fn test_max_duration_seconds_rejects_nan() {
    // The type of the setting cannot hold such a number, so a program finds the mistake before the loop does.
    for seconds in [f64::NAN, -1.0] {
        assert!(Duration::try_from_secs_f64(seconds).is_err());
    }
}
