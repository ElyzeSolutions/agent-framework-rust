use agent_framework_azurefunctions::{AgentOptions, AppSettings, FunctionApp};
use agent_framework_durable::AddressVersion;
use serde_json::Value;

use crate::host::Echo;
use crate::stage::{node, single};

fn new_app() -> FunctionApp {
    FunctionApp::new(AppSettings {
        address_version: AddressVersion::V2,
        health_check: false,
        ..AppSettings::default()
    })
}

fn options(http: bool, mcp: bool) -> AgentOptions {
    AgentOptions {
        http_endpoint: Some(http),
        mcp_tool: Some(mcp),
        ..AgentOptions::default()
    }
}

/// The names in small letters: the scheduler does not look at the case.
fn names(app: &FunctionApp) -> Vec<(String, String)> {
    let functions = app.functions().unwrap();
    let mut names: Vec<_> = functions
        .iter()
        .map(|one| (one.name().to_lowercase(), one.trigger().to_owned()))
        .collect();
    names.sort();
    names
}

#[test]
fn transform_adds_agent_and_http_triggers_for_each_agent() {
    for steps in [0, 3] {
        for (http, mcp) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut app = new_app();
            for step in 0..steps {
                let name = format!("step{step}");
                app.tasks()
                    .orchestration(&name, "", Vec::<String>::new(), |_, input| Ok(input))
                    .unwrap();
            }

            app.add_agent_with(Echo::named("testAgent"), options(http, mcp))
                .unwrap();

            let names = names(&app);
            let has =
                |name: &str, trigger: &str| names.contains(&(name.to_owned(), trigger.to_owned()));
            assert_eq!(
                names.len(),
                steps + 1 + usize::from(http) + usize::from(mcp)
            );
            assert!(has("dafx-v2-testagent", "entityTrigger"));
            assert_eq!(has("http-testagent", "httpTrigger"), http);
            assert_eq!(has("mcptool-testagent", "mcpToolTrigger"), mcp);
        }
    }
}

#[test]
fn transform_adds_triggers_for_multiple_agents() {
    let mut app = new_app();
    for (name, mcp) in [("agentA", false), ("agentB", true), ("agentC", true)] {
        app.add_agent_with(Echo::named(name), options(true, mcp))
            .unwrap();
    }

    let functions = app.functions().unwrap();

    assert_eq!(functions.len(), 8);
    let find = |name: &str| functions.iter().find(|one| one.name() == name);
    for (name, mcp) in [("agentA", false), ("agentB", true), ("agentC", true)] {
        let http = find(&format!("http-{name}")).unwrap();
        assert_eq!(http.route(), Some(format!("agents/{name}/run").as_str()));
        let tool = find(&format!("mcptool-{name}"));
        assert_eq!(tool.is_some(), mcp);
        let Some(tool) = tool else { continue };
        let properties = tool.bindings()[0]["toolProperties"].as_str().unwrap();
        let properties: Vec<Value> = serde_json::from_str(properties).unwrap();
        // The old name of the id works, and nobody shows it.
        let shown: Vec<_> = properties.iter().map(|one| &one["propertyName"]).collect();
        assert_eq!(shown, ["query", "sessionId"]);
    }
}

/// An agent that only a workflow has is no agent for a caller.
#[test]
fn transform_skips_agents_without_explicit_options() {
    let mut app = new_app();
    app.add_agent(Echo::named("standaloneAgent")).unwrap();
    let workflow = || Ok(single("orders", &node("chat", "workflowAgent")));
    app.add_workflow(workflow).unwrap();

    let names = names(&app);

    let entity = |name: &str| (name.to_owned(), "entityTrigger".to_owned());
    assert!(names.contains(&entity("dafx-v2-standaloneagent")));
    assert!(names.contains(&("http-standaloneagent".to_owned(), "httpTrigger".to_owned())));
    assert!(names.contains(&entity("dafx-v2-orders-chat")));
    let is_shown = |name: &str| name.contains("workflowagent") || name == "http-orders-chat";
    assert!(!names.iter().any(|(name, _)| is_shown(name)));
}
