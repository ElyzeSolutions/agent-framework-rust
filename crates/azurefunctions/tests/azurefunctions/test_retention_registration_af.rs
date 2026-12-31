use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_azurefunctions::{AgentOptions, AppSettings, Configure, FunctionApp};
use agent_framework_core::BoxFuture;
use agent_framework_durable::worker::{EntityCall, EntityHandler, EntityReply, Fault};
use agent_framework_durable::{Retention, StateBudget};

use crate::host::{Echo, app_with, functions};

fn settings(configure: Configure) -> AppSettings {
    AppSettings {
        health_check: false,
        http_endpoints: false,
        configure: Some(configure),
        ..AppSettings::default()
    }
}

fn invalid() -> Vec<Configure> {
    let budget = |bytes: u64, high: f64, low: f64| -> Configure {
        Arc::new(move |agent| {
            let retention = Retention::new().with_budget(StateBudget::Bytes(bytes));
            agent.with_retention(retention.with_watermarks(high, low))
        })
    };
    vec![
        budget(0, 0.85, 0.7),
        budget(8192, 0.0, 0.0),
        budget(8192, 1.1, 0.7),
        budget(8192, f64::NAN, 0.7),
        budget(8192, 0.85, -0.1),
        budget(8192, 0.7, 0.7),
        budget(8192, 0.6, 0.7),
        Arc::new(|agent| agent.with_delivery_window(Duration::ZERO)),
    ]
}

/// A setting that cannot be used is an error before the app has the agent.
#[test]
fn test_invalid_settings_fail_before_registration() {
    for wrong in invalid() {
        let mut app = app_with(settings(Arc::clone(&wrong)), []);
        assert!(app.add_agent(Echo::named("assistant")).is_err());
        assert_eq!(app.agents().count(), 0);

        let mut app: FunctionApp = app_with(AppSettings::default(), []);
        let options = AgentOptions {
            configure: Some(wrong),
            ..AgentOptions::default()
        };
        let error = app.add_agent_with(Echo::named("assistant"), options);
        assert!(error.is_err());
        assert_eq!(app.agents().count(), 0);
        assert_eq!(functions(&app, "entityTrigger"), [""; 0]);
    }
}

/// The names of the agents that a function for settings has seen.
type Seen = Arc<Mutex<Vec<String>>>;

fn noting(seen: &Seen) -> Configure {
    let seen = Arc::clone(seen);
    Arc::new(move |agent| {
        seen.lock().unwrap().push(agent.name().to_owned());
        agent
    })
}

#[test]
fn test_per_agent_overrides_leave_host_defaults_unchanged() {
    let (of_app, own) = (Seen::default(), Seen::default());
    let mut app = app_with(settings(noting(&of_app)), []);
    let options = AgentOptions {
        configure: Some(noting(&own)),
        ..AgentOptions::default()
    };

    app.add_agent_with(Echo::named("override"), options)
        .unwrap();
    app.add_agent(Echo::named("inherited")).unwrap();

    assert_eq!(*own.lock().unwrap(), ["override"]);
    assert_eq!(*of_app.lock().unwrap(), ["inherited"]);
}

/// The program has an own entity with the name of the agent.
#[test]
fn test_function_setup_failure_does_not_record_agent_metadata() {
    struct Own;

    impl EntityHandler for Own {
        fn call(&self, _: EntityCall) -> BoxFuture<'_, Result<EntityReply, Fault>> {
            Box::pin(async { Ok(EntityReply::default()) })
        }
    }

    let mut app = app_with(AppSettings::default(), []);
    app.tasks().entity("dafx-assistant", Own).unwrap();

    assert!(app.add_agent(Echo::named("assistant")).is_err());

    assert_eq!(app.agents().count(), 0);
    assert_eq!(functions(&app, "httpTrigger"), ["health_check"]);
}
