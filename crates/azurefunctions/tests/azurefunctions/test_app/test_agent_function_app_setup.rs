use agent_framework_azurefunctions::{AgentOptions, AppSettings, FunctionApp};

use crate::host::{Echo, app, app_with, functions};

fn without_health(http_endpoints: bool) -> FunctionApp {
    let settings = AppSettings {
        health_check: false,
        http_endpoints,
        ..AppSettings::default()
    };
    app_with(settings, [])
}

fn http(on: bool) -> AgentOptions {
    AgentOptions {
        http_endpoint: Some(on),
        ..AgentOptions::default()
    }
}

/// Our app is a list of functions for the host. In Python it is a class of the SDK.
#[test]
fn test_app_is_dfapp_instance() {
    let app = app([Echo::named("TestAgent")]);

    assert_eq!(functions(&app, "entityTrigger").len(), 1);
}

#[test]
fn test_setup_creates_http_trigger() {
    let app = app([Echo::named("TestAgent")]);

    let functions = app.functions().unwrap();
    let route = functions
        .iter()
        .find(|one| one.route() == Some("agents/TestAgent/run"))
        .unwrap();
    assert_eq!(route.trigger(), "httpTrigger");
    let types: Vec<_> = route.bindings().iter().map(|one| &one["type"]).collect();
    assert_eq!(types, ["httpTrigger", "http", "durableClient"]);
}

#[test]
fn test_http_function_name_uses_prefix_format() {
    let mut app = without_health(true);
    app.add_agent(Echo::named("Agent 42")).unwrap();

    assert_eq!(functions(&app, "httpTrigger"), ["http-Agent_42"]);
}

#[test]
fn test_setup_skips_http_trigger_when_disabled() {
    let mut app = without_health(false);
    app.add_agent(Echo::named("TestAgent")).unwrap();

    assert!(app.agent("TestAgent").is_some());
    assert_eq!(functions(&app, "httpTrigger"), [""; 0]);
}

#[test]
fn test_agent_override_enables_http_route_when_app_disabled() {
    let mut app = without_health(false);
    app.add_agent_with(Echo::named("OverrideAgent"), http(true))
        .unwrap();

    assert_eq!(functions(&app, "httpTrigger"), ["http-OverrideAgent"]);
    assert_eq!(functions(&app, "entityTrigger").len(), 1);
}

#[test]
fn test_agent_override_disables_http_route_when_app_enabled() {
    let mut app = without_health(true);
    app.add_agent_with(Echo::named("DisabledOverride"), http(false))
        .unwrap();

    assert_eq!(functions(&app, "httpTrigger"), [""; 0]);
    assert_eq!(functions(&app, "entityTrigger").len(), 1);
}

#[test]
fn test_multiple_apps_independent() {
    let (one, two) = (app([Echo::named("Agent1")]), app([Echo::named("Agent2")]));

    assert!(one.agent("Agent1").is_some() && one.agent("Agent2").is_none());
    assert!(two.agent("Agent2").is_some() && two.agent("Agent1").is_none());
}
