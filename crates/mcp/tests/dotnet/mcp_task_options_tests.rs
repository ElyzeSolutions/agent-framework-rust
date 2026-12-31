//! The options for long calls.

use std::time::Duration;

use agent_framework_mcp::TaskOptions;

#[test]
fn defaults_are_sane() {
    let options = TaskOptions::default();
    assert!(options.cancel_on_stop);
    assert_eq!(options.max_stuck_polls, 60);
    assert_eq!(options.max_questions, 100);
    assert_eq!(options.cancel_timeout, Duration::from_secs(5));
    assert_eq!(options.min_interval, Duration::from_millis(10));
    let longest = Duration::from_millis(u64::from(u32::MAX) - 1);
    assert_eq!(options.max_interval, longest);
    assert!(options.check().is_ok());
}
