//! Where a toolbox is, and what it is called.

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{Environment, Tool};
use agent_framework_foundry::FoundryToolbox;
use agent_framework_foundry::toolbox::FoundryToolboxBuilder;
use agent_framework_mcp::ExtraArguments;
use serde_json::json;

use crate::support::DOCS;
use crate::toolboxes::{Remote, SignIn, of, ruled};

fn toolbox(environment: Environment) -> FoundryToolboxBuilder {
    FoundryToolbox::builder(SignIn::default()).environment(environment)
}

fn at(endpoint: &str) -> Result<FoundryToolbox> {
    toolbox(Environment::empty()).endpoint(endpoint).build()
}

/// The path of the first request.
async fn path(remote: &Remote, environment: Environment) -> String {
    let toolbox = toolbox(environment).allow_non_foundry_endpoint(true);
    let toolbox = toolbox.build().unwrap();
    toolbox.connect(&of("ann", "1")).await.unwrap();
    remote.http.seen()[0].path.clone()
}

#[tokio::test]
async fn test_resolve_endpoint_prefers_explicit_env() {
    let remote = Remote::start().await;
    let endpoint = format!("{}?api-version=v1", remote.endpoint("tb"));
    let environment = Environment::empty()
        .with("TOOLBOX_ENDPOINT", endpoint)
        .with("FOUNDRY_PROJECT_ENDPOINT", "http://127.0.0.1:1")
        .with("TOOLBOX_NAME", "other");
    let path = path(&remote, environment).await;
    assert_eq!(path, "/toolboxes/tb/mcp?api-version=v1");
}

#[tokio::test]
async fn test_resolve_endpoint_builds_from_project_and_name() {
    let remote = Remote::start().await;
    let project = format!("http://127.0.0.1:{}/", remote.http.port);
    let environment = Environment::empty()
        .with("FOUNDRY_PROJECT_ENDPOINT", project)
        .with("TOOLBOX_NAME", "mybox");
    let path = path(&remote, environment).await;
    assert_eq!(path, "/toolboxes/mybox/mcp?api-version=v1");
}

#[test]
fn test_resolve_endpoint_empty_explicit_raises() {
    let environment = Environment::empty().with("TOOLBOX_ENDPOINT", "");
    let error = toolbox(environment).build().unwrap_err();
    assert!(error.message().contains("empty"), "{error}");
}

#[test]
fn test_resolve_endpoint_missing_inputs_raises() {
    let project = "https://proj.services.ai.azure.com";
    for environment in [
        Environment::empty(),
        Environment::empty().with("TOOLBOX_NAME", "mybox"),
        Environment::empty().with("FOUNDRY_PROJECT_ENDPOINT", project),
    ] {
        let error = toolbox(environment).build().unwrap_err();
        assert!(error.message().contains("TOOLBOX_ENDPOINT"), "{error}");
    }
}

#[test]
fn test_resolve_endpoint_rejects_unsafe_toolbox_name() {
    let project = "https://proj.services.ai.azure.com";
    for name in [
        "foo/../other",
        "..",
        ".",
        "a?b",
        "a#b",
        "a%2fb",
        "a b",
        "a\\b",
    ] {
        let environment = Environment::empty()
            .with("FOUNDRY_PROJECT_ENDPOINT", project)
            .with("TOOLBOX_NAME", name);
        let by_code = toolbox(Environment::empty()).in_project(project, name);
        for result in [toolbox(environment).build(), by_code.build()] {
            let error = result.unwrap_err();
            let text = error.message();
            assert!(text.contains("single URL path segment"), "{name}: {text}");
        }
    }
}

#[test]
fn test_toolbox_name_from_endpoint() {
    for (path, name) in [
        ("toolboxes/alpha/mcp?api-version=v1", "alpha"),
        ("toolboxes/beta/versions/3/mcp", "beta"),
        ("something/else", "toolbox"),
    ] {
        let endpoint = format!("https://h.services.ai.azure.com/{path}");
        assert_eq!(at(&endpoint).unwrap().name(), name);
    }
}

#[tokio::test]
async fn test_init_derives_name_and_defaults() {
    let remote = Remote::start().await;
    crate::support::echo(&remote);
    let toolbox = remote.builder().endpoint(remote.endpoint("sales"));
    let toolbox = toolbox.build().unwrap();
    assert_eq!(toolbox.name(), "sales");
    // A toolbox gives tools and no prompts.
    let tools = toolbox.tools(&of("ann", "1"), None).await.unwrap();
    let names: Vec<_> = tools.iter().map(Tool::name).collect();
    assert_eq!(names, ["get_weather"]);
    assert_eq!(remote.http.calls("prompts/list").len(), 0);
}

#[test]
fn test_init_rejects_non_foundry_endpoint_unless_opted_out() {
    for endpoint in [
        "http://h.services.ai.azure.com/toolboxes/sales/mcp",
        "https://tools.example.com/toolboxes/sales/mcp",
        "https://services.ai.azure.com.example.com/toolboxes/sales/mcp",
        "https://evilservices.ai.azure.com/toolboxes/sales/mcp",
        "https://user:secret@h.services.ai.azure.com/toolboxes/sales/mcp",
        "http://localhost:8080/toolboxes/sales/mcp",
    ] {
        let by_code = || toolbox(Environment::empty()).endpoint(endpoint);
        let by_name = || toolbox(Environment::empty().with("TOOLBOX_ENDPOINT", endpoint));
        for builder in [&by_code as &dyn Fn() -> FoundryToolboxBuilder, &by_name] {
            let error = builder().build().unwrap_err();
            let text = error.message();
            assert!(text.contains("allow_non_foundry_endpoint"), "{text}");
            assert!(!format!("{error:?}").contains("secret"), "{error:?}");
            let allowed = builder().allow_non_foundry_endpoint(true).build();
            assert_eq!(allowed.unwrap().name(), "sales");
        }
    }
}

#[test]
fn test_init_accepts_cognitive_services_foundry_host() {
    let toolbox = at("https://H.CognitiveServices.Azure.com/toolboxes/sales/mcp");
    assert_eq!(toolbox.unwrap().name(), "sales");
}

#[tokio::test]
async fn test_init_forwards_additional_tool_arguments_and_parent_kwargs() {
    let remote = Remote::start().await;
    remote.set_tools([ruled(DOCS, "never".into()), ruled("search", "never".into())]);
    let toolbox = remote.builder().server(|server| {
        let extra = ExtraArguments::new().for_all(["tenant_id"]);
        let extra = extra.for_tool("search", ["thread"]);
        server.description("Sales tools").extra_arguments(extra)
    });
    let toolbox = toolbox.build().unwrap();
    assert_eq!(toolbox.server().description(), Some("Sales tools"));
    let arguments = json!({"tenant_id": "t", "thread": "x", "city": "Bern", "other": 1});
    let arguments: &JsonMap = arguments.as_object().unwrap();
    let ann = of("ann", "1");
    for name in [DOCS, "search"] {
        let call = toolbox.server();
        let call = call.call_tool(name, arguments.clone(), &ann);
        call.await.unwrap();
    }
    let calls = remote.http.calls("tools/call").into_iter();
    let sent: Vec<_> = calls
        .map(|call| call.body["params"]["arguments"].clone())
        .collect();
    let to_all = json!({"tenant_id": "t", "city": "Bern"});
    let to_one = json!({"tenant_id": "t", "city": "Bern", "thread": "x"});
    assert_eq!(sent, [to_all, to_one]);
}
