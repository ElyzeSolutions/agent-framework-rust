use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_azurefunctions::{AgentOptions, AppSettings, AuthLevel, Configure};
use agent_framework_core::telemetry::features;

use crate::host::{Echo, app, app_with, functions};

/// Counts the agents that it changes.
fn counting() -> (Configure, Arc<AtomicUsize>) {
    let count = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&count);
    let configure: Configure = Arc::new(move |agent| {
        seen.fetch_add(1, Ordering::Relaxed);
        agent
    });
    (configure, count)
}

fn with_default(configure: Configure) -> AppSettings {
    AppSettings {
        configure: Some(configure),
        ..AppSettings::default()
    }
}

#[test]
fn test_init_with_defaults() {
    let app = app([Echo::named("TestAgent")]);

    assert_eq!(features::AZUREFUNCTIONS, 78);
    assert_eq!(app.agents().count(), 1);
    assert!(app.agent("TestAgent").is_some());
    assert!(app.settings().health_check);
}

#[test]
fn test_init_with_custom_auth_level() {
    let settings = AppSettings {
        auth_level: AuthLevel::Admin,
        ..AppSettings::default()
    };
    let app = app_with(settings, [Echo::named("TestAgent")]);

    assert!(app.agent("TestAgent").is_some());
    for function in app.functions().unwrap() {
        if function.trigger() == "httpTrigger" {
            assert_eq!(function.bindings()[0]["authLevel"], "admin");
        }
    }
}

#[test]
fn test_init_with_health_check_disabled() {
    let settings = AppSettings {
        health_check: false,
        ..AppSettings::default()
    };
    let app = app_with(settings, [Echo::named("TestAgent")]);

    assert_eq!(functions(&app, "httpTrigger"), ["http-TestAgent"]);
}

#[test]
fn test_init_with_http_endpoints_disabled() {
    let settings = AppSettings {
        http_endpoints: false,
        ..AppSettings::default()
    };
    let app = app_with(settings, [Echo::named("TestAgent")]);

    assert_eq!(functions(&app, "httpTrigger"), ["health_check"]);
}

#[test]
fn test_init_stores_agent_reference() {
    let app = app([Echo::named("TestAgent")]);

    let agent = app.agent("TestAgent").unwrap();
    assert_eq!(agent.info().name.as_deref(), Some("TestAgent"));
}

#[test]
fn test_add_agent_uses_specific_callback() {
    let ((default, defaults), (own, owns)) = (counting(), counting());
    let mut app = app_with(with_default(default), []);

    let options = AgentOptions {
        configure: Some(own),
        ..AgentOptions::default()
    };
    app.add_agent_with(Echo::named("CallbackAgent"), options)
        .unwrap();

    assert_eq!(owns.load(Ordering::Relaxed), 1);
    assert_eq!(defaults.load(Ordering::Relaxed), 0);
}

#[test]
fn test_default_callback_applied_when_no_specific() {
    let (default, count) = counting();
    let mut app = app_with(with_default(default), []);

    app.add_agent(Echo::named("DefaultAgent")).unwrap();

    assert_eq!(count.load(Ordering::Relaxed), 1);
}

#[test]
fn test_init_with_agents_uses_default_callback() {
    let (default, count) = counting();

    app_with(with_default(default), [Echo::named("InitAgent")]);

    assert_eq!(count.load(Ordering::Relaxed), 1);
}
