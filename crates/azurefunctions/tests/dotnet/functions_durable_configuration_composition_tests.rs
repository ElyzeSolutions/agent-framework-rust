//! Agents and workflows in one app.

use std::sync::Arc;

use agent_framework_azurefunctions::{AppSettings, FunctionApp, WorkflowOptions};
use agent_framework_core::types::Result;
use agent_framework_durable::{AddressVersion, DurableAgent};
use agent_framework_testkit::in_time;
use agent_framework_workflows::Workflow;

use crate::host::Echo;
use crate::stage::{echoing, node, single};

fn new_app(version: AddressVersion) -> FunctionApp {
    FunctionApp::new(AppSettings {
        address_version: version,
        health_check: false,
        ..AppSettings::default()
    })
}

/// A workflow with one agent as its executor `chat`.
fn with_agent(
    workflow: &'static str,
    agent: &'static str,
) -> impl Fn() -> Result<Workflow> + Send + Sync + 'static {
    move || Ok(single(workflow, &node("chat", agent)))
}

/// A workflow without an agent.
fn plain(name: &'static str) -> impl Fn() -> Result<Workflow> + Send + Sync + 'static {
    move || Ok(echoing(name)())
}

/// The names of all functions in small letters. No name is there two times.
fn names(app: &FunctionApp) -> Vec<String> {
    let functions = app.functions().unwrap();
    let mut names: Vec<_> = functions
        .iter()
        .map(|one| one.name().to_lowercase())
        .collect();
    names.sort();
    let count = names.len();
    names.dedup();
    assert_eq!(names.len(), count, "{names:?}");
    names
}

/// Two steps in both orders. The second one fails, and it leaves the app as it was.
fn check_collision(version: AddressVersion, agent: &str, workflow: &'static str) {
    let mut app = new_app(version);
    app.add_agent(Echo::named(agent)).unwrap();
    let before = names(&app);
    assert!(app.add_workflow(plain(workflow)).is_err());
    assert_eq!(names(&app), before);

    let mut app = new_app(version);
    if app.add_workflow(plain(workflow)).is_ok() {
        let before = names(&app);
        assert!(app.add_agent(Echo::named(agent)).is_err());
        assert_eq!(names(&app), before);
    }
}

/// Each function of the app has code, in each order of the agents and workflows.
async fn check_routes(is_agent_first: bool) {
    let mut app = new_app(AddressVersion::V1);
    let options = WorkflowOptions {
        mcp_tool: true,
        ..WorkflowOptions::default()
    };
    if is_agent_first {
        app.add_agent(Echo::named("writer")).unwrap();
    }
    app.add_workflow_with(with_agent("orders", "inner"), options)
        .unwrap();
    if !is_agent_first {
        app.add_agent(Echo::named("writer")).unwrap();
    }
    let handler = app.into_handler().unwrap();
    let unknown = in_time(handler.invoke("unknown", b"{}")).await;
    assert_eq!(unknown.0, 404);
    let functions = handler.functions();
    assert_eq!(functions.len(), 8);
    for function in functions {
        // The body is not one of the host, so each function says what it misses.
        let (status, body) = in_time(handler.invoke(function.name(), b"{}")).await;
        assert_ne!(status, 404, "{function:?} {body}");
    }
}

#[tokio::test]
async fn configure_durable_agents_then_workflows_routes_all_built_in_entry_points_async() {
    check_routes(true).await;
}

#[tokio::test]
async fn configure_durable_workflows_then_agents_routes_all_built_in_entry_points_async() {
    check_routes(false).await;
}

#[test]
fn configure_durable_options_does_not_give_workflow_registered_agents_an_http_endpoint() {
    let mut app = new_app(AddressVersion::V2);
    app.add_workflow(with_agent("implicit", "ImplicitAgent"))
        .unwrap();
    let names = names(&app);
    assert!(names.contains(&"dafx-v2-implicit-chat".to_owned()));
    assert!(!names.contains(&"dafx-implicit-chat".to_owned()));
    let is_agent = |name: &String| name.contains("implicitagent") || name.starts_with("http-");
    assert!(!names.iter().any(is_agent), "{names:?}");
}

/// The conversations of a workflow have an own name, so the agent can also be there on its own.
fn check_promoted(is_agent_first: bool) {
    let mut app = new_app(AddressVersion::V2);
    if is_agent_first {
        app.add_agent(Echo::named("shared")).unwrap();
    }
    app.add_workflow(with_agent("orders", "shared")).unwrap();
    if !is_agent_first {
        app.add_agent(Echo::named("shared")).unwrap();
    }
    let names = names(&app);
    for name in ["dafx-v2-shared", "http-shared", "dafx-v2-orders-chat"] {
        assert!(names.contains(&name.to_owned()), "{name} {names:?}");
    }
    assert_eq!(names.len(), 7);
    assert_eq!(app.agents().count(), 2);
}

#[test]
fn configure_durable_workflows_then_agents_gives_promoted_agent_its_own_http_endpoint() {
    check_promoted(false);
}

#[test]
fn configure_durable_agents_then_workflows_generates_shared_agent_functions_exactly_once() {
    check_promoted(true);
}

/// Two workflows and the app have the same agent.
#[test]
fn configure_durable_workflows_then_agents_generates_promoted_agent_functions_exactly_once() {
    let mut app = new_app(AddressVersion::V2);
    app.add_workflow(with_agent("first", "shared")).unwrap();
    app.add_workflow(with_agent("second", "shared")).unwrap();
    app.add_agent(Echo::named("shared")).unwrap();
    app.add_agent(Echo::named("other")).unwrap();
    let names = names(&app);
    let entities = names.iter().filter(|name| {
        name.ends_with("shared") || name.ends_with("chat") || name.ends_with("other")
    });
    let expected = [
        "dafx-v2-first-chat",
        "dafx-v2-other",
        "dafx-v2-second-chat",
        "dafx-v2-shared",
        "http-other",
        "http-shared",
    ];
    assert_eq!(entities.collect::<Vec<_>>(), expected);
}

#[test]
fn configure_durable_options_phase2_process_legacy_entities_emits_both_v2_and_legacy_triggers_without_duplicates()
 {
    for is_agent_first in [false, true] {
        let mut app = FunctionApp::new(AppSettings {
            address_version: AddressVersion::V2,
            configure: Some(Arc::new(DurableAgent::with_old_sessions)),
            ..AppSettings::default()
        });
        if is_agent_first {
            app.add_agent(Echo::named("shared")).unwrap();
        }
        let options = WorkflowOptions {
            old_runs: true,
            ..WorkflowOptions::default()
        };
        app.add_workflow_with(with_agent("orders", "only-there"), options)
            .unwrap();
        if !is_agent_first {
            app.add_agent(Echo::named("shared")).unwrap();
        }
        let names = names(&app);
        for name in [
            "dafx-shared",
            "dafx-v2-shared",
            "http-shared",
            "dafx-orders",
            "dafx-v2-orders",
            "dafx-orders-chat",
            "dafx-v2-orders-chat",
        ] {
            assert!(names.contains(&name.to_owned()), "{name} {names:?}");
        }
        assert!(!names.iter().any(|name| name.contains("only-there")));
    }
}

/// The run of a workflow and the conversations of an agent would be the same function.
#[test]
fn configure_durable_options_cross_kind_collision_between_workflow_v2_writer_and_agent_writer_throws_invalid_operation_exception()
 {
    check_collision(AddressVersion::V1, "Writer", "writer");
    check_collision(AddressVersion::V2, "Writer", "writer");
    check_collision(AddressVersion::V2, "Writer", "v2-Writer");
}

/// The step `echo` of the workflow and an agent.
#[test]
fn configure_durable_options_cross_kind_collision_between_activity_v2_writer_and_agent_writer_throws_invalid_operation_exception()
 {
    check_collision(AddressVersion::V1, "Editorial-Echo", "editorial");
}

/// The status of `orders` and the run of `orders-status`.
#[test]
fn configure_durable_workflows_status_endpoint_name_collision_throws_invalid_operation_exception() {
    for (first, second) in [("orders", "orders-status"), ("orders-status", "orders")] {
        let mut app = new_app(AddressVersion::V1);
        app.add_workflow(plain(first)).unwrap();
        let before = names(&app);
        let error = app.add_workflow(plain(second)).unwrap_err().to_string();
        assert!(error.contains("dafx-orders-status"), "{error}");
        assert_eq!(names(&app), before);
        assert_eq!(app.workflows().collect::<Vec<_>>(), [first]);
    }
}

#[test]
fn configure_durable_workflows_names_containing_http_prefix_generate_distinct_functions() {
    let mut app = new_app(AddressVersion::V1);
    let options = WorkflowOptions {
        mcp_tool: true,
        ..WorkflowOptions::default()
    };
    for name in ["orders-http-sync", "orders-sync"] {
        app.add_workflow_with(plain(name), options.clone()).unwrap();
    }
    let names = names(&app);
    for name in ["dafx-orders-http-sync", "dafx-orders-sync"] {
        assert!(names.contains(&name.to_owned()));
        assert!(names.contains(&format!("{name}-start")));
        assert!(names.contains(&format!("{name}-status")));
    }
    assert_eq!(names.len(), 12);
}
