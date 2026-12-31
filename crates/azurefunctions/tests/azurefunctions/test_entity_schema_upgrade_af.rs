mod upgrade;

use std::sync::Arc;

use agent_framework_azurefunctions::{
    AppSettings, Configure, HttpRequest, WorkflowOptions, host_json,
};
use agent_framework_durable::names::orchestration_name;
use agent_framework_durable::{AddressVersion, AgentSessionId, DurableAgent};
use http::Method;
use serde_json::{Value, json};

use crate::host::{Echo, Host, app, app_with, functions, outcome};
use crate::stage::{Stage, Todo, node, single, status};

/// An app whose new conversations have addresses of the second generation.
fn second(legacy: bool) -> AppSettings {
    let old: Configure = Arc::new(DurableAgent::with_old_sessions);
    AppSettings {
        address_version: AddressVersion::V2,
        configure: legacy.then_some(old),
        health_check: false,
        mcp_tools: true,
        ..AppSettings::default()
    }
}

fn web(legacy: bool) -> Host {
    Host::new(app_with(second(legacy), [Echo::named("web")])).asleep()
}

fn request(session: Option<&str>, is_text: bool) -> HttpRequest {
    let (kind, body) = if is_text {
        ("text/plain", "hello".to_owned())
    } else {
        ("application/json", json!({"message": "hello"}).to_string())
    };
    let request = HttpRequest::new(Method::POST, "http://localhost/agents/web/run")
        .with_header("Content-Type", kind)
        .with_query("waitForResponse", "false")
        .with_body(body);
    match session {
        Some(session) => request.with_query("sessionId", session),
        None => request,
    }
}

/// The name of the entity for this id, when a caller of the tool or of the route gives it.
async fn entity(host: &Host, agent: &str, session: Option<&str>) -> String {
    host.run(agent, &request(session, false)).await;
    host.signals().last().unwrap().entity.name().to_owned()
}

#[tokio::test]
async fn test_functions_http_and_mcp_keep_existing_addresses_and_version_new_sessions() {
    let host = Host::new(app_with(second(true), [Echo::named("assistant")])).asleep();
    for (session, name) in [
        (None, "dafx-v2-assistant"),
        (Some("original-key"), "dafx-assistant"),
        (Some("@assistant@original-key"), "dafx-assistant"),
        (Some("@dafx-v2-assistant@new-key"), "dafx-v2-assistant"),
    ] {
        assert_eq!(entity(&host, "assistant", session).await, name);
    }
    let unknown = request(Some("@dafx-v3-assistant@key"), false);
    assert_eq!(host.run("assistant", &unknown).await.status, 400);
    assert_eq!(host.signals().len(), 4);
}

#[tokio::test]
async fn test_functions_isolated_historical_version_looking_names_keep_registered_and_parsed_addresses()
 {
    for name in ["v2-assistant", "V3-customer"] {
        let app = app([Echo::named(name)]);
        let found = functions(&app, "entityTrigger");
        let expected = format!("dafx-{name}");
        assert!(found[0].eq_ignore_ascii_case(&expected), "{found:?}");

        let host = Host::new(app).asleep();
        let address = format!("@{name}@key");
        for session in [address.as_str(), "key"] {
            let entity = entity(&host, name, Some(session)).await;
            assert!(entity.eq_ignore_ascii_case(&expected), "{entity}");
        }
    }
}

#[test]
fn test_functions_two_phase_namespace_policy_does_not_apply_to_other_generations() {
    for legacy in [false, true] {
        let mut app = app_with(second(legacy), []);
        assert!(app.add_agent(Echo::named("V2-assistant")).is_err());

        app.add_agent(Echo::named("V3-customer")).unwrap();

        let names = functions(&app, "entityTrigger");
        let has = |name: &str| names.iter().any(|one| one.eq_ignore_ascii_case(name));
        assert!(has("dafx-v2-V3-customer"));
        assert_eq!(has("dafx-V3-customer"), legacy);
    }
}

#[tokio::test]
async fn test_registered_http_handler_selects_new_generation_and_returns_reusable_address() {
    for legacy in [false, true] {
        for is_text in [false, true] {
            for supplied in [
                None,
                Some(""),
                Some("original-key"),
                Some("@dafx-v2-web@new-key"),
            ] {
                let host = web(legacy);

                let reply = host.run("web", &request(supplied, is_text)).await;

                assert_eq!(reply.status, 202);
                let entity = host.signal().entity;
                let is_old = supplied == Some("original-key");
                assert_eq!(
                    entity.name(),
                    if is_old { "dafx-web" } else { "dafx-v2-web" }
                );
                let returned = if is_text {
                    reply.header("x-ms-session-id").unwrap().to_owned()
                } else {
                    let body: Value = serde_json::from_str(&reply.body).unwrap();
                    body["sessionId"].as_str().unwrap().to_owned()
                };
                let new = format!("@dafx-v2-web@{}", entity.key());
                let supplied = supplied.filter(|id| !id.is_empty());
                assert_eq!(returned, supplied.unwrap_or(&new));

                let again = request(Some(&returned), is_text);
                assert_eq!(host.run("web", &again).await.status, 202);
                assert_eq!(host.signals()[1].entity, entity);
            }
        }
    }
}

#[tokio::test]
async fn test_registered_mcp_handler_selects_address_and_rejects_unknown_generations() {
    for legacy in [false, true] {
        for supplied in [
            None,
            Some("original-key"),
            Some("@dafx-v2-web@new-key"),
            Some("@dafx-v3-web@key"),
        ] {
            let host = web(legacy);
            let mut arguments = json!({"query": "hello"});
            if let Some(session) = supplied {
                arguments["sessionId"] = session.into();
            }

            let answer = host.tool("web", &json!({"arguments": arguments})).await;

            // Nobody does the work here, so the time of each call is over.
            let error = answer.unwrap_err().to_string();
            if supplied == Some("@dafx-v3-web@key") {
                assert!(error.contains("Invalid session ID"), "{error}");
                assert!(host.signals().is_empty());
                continue;
            }
            let is_old = supplied == Some("original-key");
            let entity = host.signal().entity;
            assert_eq!(
                entity.name(),
                if is_old { "dafx-web" } else { "dafx-v2-web" }
            );
        }
    }
}

#[tokio::test]
async fn test_registered_handlers_preserve_ambiguous_historical_logical_names() {
    let agent = "dafx-v2-web";
    for (supplied, name) in [
        ("@dafx-v2-web@original-key", "dafx-dafx-v2-web"),
        ("@dafx-v2-dafx-v2-web@original-key", "dafx-v2-dafx-v2-web"),
    ] {
        let app = app_with(second(true), [Echo::named(agent)]);
        assert_eq!(functions(&app, "httpTrigger"), ["http-dafx_v2_web"]);
        let host = Host::new(app).asleep();

        let reply = host.run(agent, &request(Some(supplied), false)).await;
        assert_eq!(reply.status, 202);
        let body: Value = serde_json::from_str(&reply.body).unwrap();
        assert_eq!(body["sessionId"], supplied);
        let arguments = json!({"query": "hello", "sessionId": supplied});
        assert!(
            host.tool(agent, &json!({"arguments": arguments}))
                .await
                .is_err()
        );

        assert_eq!(host.signals().len(), 2);
        for signal in host.signals() {
            assert_eq!(signal.entity.name(), name);
            assert_eq!(signal.entity.key(), "original-key");
        }
    }
}

/// The app has the entities of the first generation only when a setting says so.
#[test]
fn test_functions_requires_explicit_host_filtering_configuration_acknowledgement() {
    let names = |legacy| {
        let app = app_with(second(legacy), [Echo::named("assistant")]);
        let mut names = functions(&app, "entityTrigger");
        names.sort();
        names
    };
    assert_eq!(names(false), ["dafx-v2-assistant"]);
    assert_eq!(names(true), ["dafx-assistant", "dafx-v2-assistant"]);
    // The scheduler sends only the work for which the app has a function.
    let store = &host_json("app")["extensions"]["durableTask"]["storageProvider"];
    assert_eq!(store["workItemFilteringEnabled"], true);
}

#[tokio::test]
async fn test_functions_handler_rejects_unsupported_state_without_changes_or_model_calls() {
    let session = AgentSessionId::new("assistant", "original-key").with_version(AddressVersion::V1);
    let entity = session.entity().unwrap();
    let current = |mark: Value| {
        let data =
            json!({"conversationHistory": [], "terminalResults": {}, "completionReceipts": {}});
        let mut state = json!({"schemaVersion": "2.0.0", "data": data});
        state["dafxSchema"] = mark;
        state
    };
    let old = |field: &str, value: Value| {
        let mut state = json!({"schemaVersion": "1.2.0", "data": {"conversationHistory": []}});
        state["data"][field] = value;
        state
    };
    let future = json!({"schemaVersion": "3.0.0", "data": {"conversationHistory": []}});
    for state in [
        future,
        current(Value::Null),
        old("ingestedPositions", json!({"producer": 5})),
        old("truncation", json!({"evictedMessageCount": 1})),
        old("session", json!({"session_id": "different", "state": {}})),
    ] {
        for operation in ["run", "reset", "expire_responses", "delete"] {
            let host = Host::new(app_with(second(true), [Echo::named("assistant")]));
            let request = json!({"message": "hello", "correlationId": "turn-1"});
            let request = (operation == "run").then_some(&request);
            let state = state.to_string();

            let batch = host
                .operation(&entity, operation, request, Some(&state))
                .await;

            assert!(outcome(&batch).is_err(), "{operation}: {state}");
            assert_eq!(batch.entity_state, Some(state));
        }
    }
}

/// In the second generation, `dafx-v2-orders` is the name of the workflow `orders`.
#[test]
fn test_functions_workflow_registration_checks_only_opted_in_namespace() {
    let workflow = || Ok(single("v2-orders", &node("chat", "assistant")));
    let mut app = app_with(second(false), []);
    assert!(app.add_workflow(workflow).is_err());
    assert_eq!(functions(&app, "orchestrationTrigger"), [""; 0]);

    let mut app = app_with(AppSettings::default(), []);
    app.add_workflow(workflow).unwrap();
    assert_eq!(functions(&app, "orchestrationTrigger"), ["dafx-v2-orders"]);
}

/// The conversations of a run have addresses of the generation of its name.
#[tokio::test]
async fn test_generated_functions_workflow_dispatch_depends_on_recorded_name_not_fleet() {
    for version in [AddressVersion::V1, AddressVersion::V2] {
        let mut app = app_with(second(false), []);
        let options = WorkflowOptions {
            old_runs: true,
            ..WorkflowOptions::default()
        };
        let workflow = || Ok(single("schema-workflow", &node("chat", "assistant")));
        app.add_workflow_with(workflow, options).unwrap();
        let host = Stage::new(app);
        let name = orchestration_name("schema-workflow", version).unwrap();
        let input = json!({"_durable_workflow_version": 2, "input": "hello"});

        host.begin(&name, "original-workflow-id", None, &input)
            .await;

        let [Todo::Ask { entity, .. }] = &*host.waiting() else {
            panic!("the run must ask its agent");
        };
        let prefix = version.prefix();
        let expected = format!("@{prefix}schema-workflow-chat@original-workflow-id");
        assert_eq!(*entity, expected);
        assert_eq!(host.log().asked, []);
        // The routes know the runs of both.
        let run = status("schema-workflow", "original-workflow-id");
        assert_eq!(host.status("schema-workflow", &run).await.status, 200);
    }
}
