use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_azurefunctions::{
    AgentOptions, AppSettings, Configure, FunctionApp, WorkflowOptions,
};
use agent_framework_core::BoxFuture;
use agent_framework_durable::worker::{EntityCall, EntityHandler, EntityReply, Fault};
use agent_framework_durable::{Retention, StateBudget};
use agent_framework_workflows::Workflow;

use crate::host::{Echo, app_with, functions};
use crate::stage::{chain, echoing, inside, made, node, single};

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

/// A workflow with an agent, and with an agent in the workflow inside.
fn nested() -> Workflow {
    let inner = single("inner", &node("node0", "inneragent"));
    let steps = [node("node0", "outeragent"), inside("node1", &inner)];
    chain("outer", &steps)
}

/// Each agent once, although a program can make its durable form more than one time.
fn names(seen: &Seen) -> Vec<String> {
    let mut names = seen.lock().unwrap().clone();
    names.sort();
    names.dedup();
    names
}

#[test]
fn test_workflow_defaults_apply_to_nested_agents_not_standalone_agents() {
    let (of_app, of_workflows) = (Seen::default(), Seen::default());
    let settings = AppSettings {
        workflow_agents: Some(noting(&of_workflows)),
        ..settings(noting(&of_app))
    };
    let mut app = app_with(settings, [Echo::named("standalone")]);

    app.add_workflow(made(nested())).unwrap();

    assert_eq!(names(&of_app), ["standalone"]);
    assert_eq!(names(&of_workflows), ["inner-node0", "outer-node0"]);
}

#[test]
fn test_per_workflow_overrides_apply_to_all_new_nested_agents() {
    let (of_workflows, own) = (Seen::default(), Seen::default());
    let settings = AppSettings {
        workflow_agents: Some(noting(&of_workflows)),
        ..AppSettings::default()
    };
    let mut app = app_with(settings, []);
    let options = WorkflowOptions {
        configure: Some(noting(&own)),
        ..WorkflowOptions::default()
    };

    app.add_workflow_with(made(nested()), options).unwrap();
    let other = single("inherited", &node("node0", "other"));
    app.add_workflow(made(other)).unwrap();

    assert_eq!(app.workflows().count(), 2);
    assert_eq!(names(&own), ["inner-node0", "outer-node0"]);
    assert_eq!(names(&of_workflows), ["inherited-node0"]);
}

/// A workflow with a wrong name changes nothing in the app, also not with an agent that is right.
#[test]
fn test_constructor_keeps_name_validation_before_workflow_traversal() {
    for wrong in ["", "invalid name"] {
        let seen = Seen::default();
        let mut app = app_with(settings(noting(&seen)), []);
        app.add_workflow(made(echoing("valid")())).unwrap();
        let before = functions(&app, "activityTrigger");

        let workflow = move || Ok(single(wrong, &node("chat", "invalid")));
        let error = app.add_workflow(workflow).unwrap_err().to_string();

        assert!(error.to_lowercase().contains("workflow name"), "{error}");
        assert_eq!(names(&seen), [""; 0]);
        assert_eq!(app.workflows().collect::<Vec<_>>(), ["valid"]);
        assert_eq!(functions(&app, "activityTrigger"), before);
        assert_eq!(functions(&app, "entityTrigger"), [""; 0]);
    }
}
