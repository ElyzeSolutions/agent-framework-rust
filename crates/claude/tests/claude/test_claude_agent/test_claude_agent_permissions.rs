use agent_framework_claude::ClaudeOptions;
use agent_framework_core::Environment;

use crate::fake::FakeClaude;

#[test]
fn test_default_permission_mode() {
    assert_eq!(
        FakeClaude::default().agent().options().permission_mode,
        None
    );
}

#[test]
fn test_permission_mode_from_settings() {
    let environment = Environment::empty().with("CLAUDE_AGENT_PERMISSION_MODE", "acceptEdits");
    let agent = FakeClaude::default()
        .builder()
        .environment(environment)
        .build()
        .unwrap();
    assert_eq!(
        agent.options().permission_mode.as_deref(),
        Some("acceptEdits")
    );
}

#[test]
fn test_permission_mode_in_options() {
    let options = ClaudeOptions {
        permission_mode: Some("bypassPermissions".into()),
        ..ClaudeOptions::default()
    };
    let agent = FakeClaude::default()
        .builder()
        .options(options)
        .build()
        .unwrap();
    assert_eq!(
        agent.options().permission_mode.as_deref(),
        Some("bypassPermissions")
    );
}
