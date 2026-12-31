//! Python: `devui/tests/devui/test_execution.py`.

mod agents;
mod parsing;
mod workflows;

use agent_framework_devui::{DevUi, Entity};
use agent_framework_testkit::FakeClient;
use agent_framework_workflows::{Context, Executor, Workflow, WorkflowBuilder, WorkflowData};
use serde_json::{Value, json};

use crate::helpers::{chat_agent, entities, loader};
use crate::site::Site;

/// A server with a real agent and a fake model.
fn agent_site() -> (Site, FakeClient) {
    let client = FakeClient::default();
    let agent = chat_agent(&client, "test_agent", "Test Chat Agent");
    let site = Site::new(DevUi::new().entity(Entity::agent(agent).id("test_agent")));
    (site, client)
}

fn workflow_site(workflow: Workflow) -> Site {
    Site::new(DevUi::new().entity(Entity::workflow(workflow).id("workflow")))
}

/// A workflow with one step: it takes a value and says a text about it.
fn one_step<T: WorkflowData>(say: impl Fn(T) -> String + Send + Sync + 'static) -> Workflow {
    let start = Executor::function("process", move |input: T, ctx: Context<(), String>| {
        ctx.output(say(input));
        async { Ok(()) }
    });
    let workflow = WorkflowBuilder::new(start.unwrap()).name("Test Workflow");
    workflow.build().unwrap()
}

/// The answer of a run without a stream.
async fn whole(site: &Site, order: Value) -> Value {
    let response = site.post("/v1/responses", &order).await.json();
    assert_eq!(response["object"], "response");
    assert_ne!(response["output"], json!([]));
    response
}

fn folder_site() -> (Site, tempfile::TempDir) {
    let folder = entities();
    let devui = DevUi::new().folder(folder.path(), loader(&FakeClient::default()));
    (Site::new(devui), folder)
}

#[test]
fn test_executor_entity_discovery() {
    let (site, _folder) = folder_site();
    let all = site.server.runner().registry.list();
    let mut kinds: Vec<&str> = all.iter().map(|info| info.kind.as_str()).collect();
    kinds.sort_unstable();
    assert_eq!(kinds, ["agent", "workflow"]);
}

#[test]
fn test_executor_get_entity_info() {
    let (site, _folder) = folder_site();
    let registry = &site.server.runner().registry;
    for info in registry.list() {
        assert_eq!(registry.find(&info.id), Some(info));
    }
}

#[tokio::test]
async fn test_get_entity_info_raises_for_invalid_id() {
    let (site, _folder) = folder_site();
    let runner = site.server.runner();
    assert!(runner.registry.find("nonexistent_agent").is_none());
    let error = runner.registry.load("nonexistent_agent").await.unwrap_err();
    assert!(error.to_string().contains("nonexistent_agent"));
    let order = json!({ "metadata": { "entity_id": "nonexistent_agent" }, "input": "hi" });
    assert_eq!(site.post("/v1/responses", &order).await.status, 404);
}
