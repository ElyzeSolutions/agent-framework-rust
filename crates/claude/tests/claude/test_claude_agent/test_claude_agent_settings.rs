use agent_framework_claude::ClaudeSettings;
use agent_framework_core::{Environment, Settings};

fn settings(environment: Environment) -> Settings {
    Settings::new(ClaudeSettings::PREFIX).with_environment(environment)
}

#[test]
fn test_default_values() {
    let loaded = ClaudeSettings::default().load(&settings(Environment::empty()));
    assert_eq!(loaded.unwrap(), ClaudeSettings::default());
}

#[test]
fn test_explicit_values() {
    let given = ClaudeSettings {
        cli_path: Some("/usr/local/bin/claude".into()),
        model: Some("sonnet".into()),
        cwd: Some("/home/user/project".into()),
        permission_mode: Some("default".into()),
        max_turns: Some(10),
        max_budget_usd: Some(5.0),
    };
    let names = [
        "CLI_PATH",
        "MODEL",
        "CWD",
        "PERMISSION_MODE",
        "MAX_TURNS",
        "MAX_BUDGET_USD",
    ];
    let add =
        |environment: Environment, name| environment.with(format!("CLAUDE_AGENT_{name}"), "7");
    let environment = names.into_iter().fold(Environment::empty(), add);
    assert_eq!(given.clone().load(&settings(environment)).unwrap(), given);
}

#[test]
fn test_env_variable_loading() {
    let environment = Environment::empty()
        .with("CLAUDE_AGENT_MODEL", "opus")
        .with("CLAUDE_AGENT_MAX_TURNS", "20");
    let loaded = ClaudeSettings::default()
        .load(&settings(environment))
        .unwrap();
    assert_eq!(loaded.model.as_deref(), Some("opus"));
    assert_eq!(loaded.max_turns, Some(20));
}
