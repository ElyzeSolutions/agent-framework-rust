//! The names of agents and workflows. .NET keeps them in the services of the program, and here the list of the screen has them.

use agent_framework_devui::entity::Registry;
use agent_framework_devui::{DevUi, Entity};
use agent_framework_testkit::ActingAgent;
use agent_framework_workflows::{Context, Executor, Workflow, WorkflowBuilder};
use serde_json::json;

use crate::site::{Site, types};

/// Two steps, one after the other.
fn sequential(name: Option<&str>) -> Workflow {
    let first = Executor::function("first", |text: String, ctx: Context<String>| {
        ctx.send(text);
        async { Ok(()) }
    });
    let second = Executor::function("second", |text: String, ctx: Context<(), String>| {
        ctx.output(format!("{text}!"));
        async { Ok(()) }
    });
    let (first, second) = (first.unwrap(), second.unwrap());
    let builder = WorkflowBuilder::new(&first).edge(&first, &second);
    let builder = match name {
        Some(name) => builder.name(name),
        None => builder,
    };
    builder.build().unwrap()
}

fn agent(name: &str) -> Entity {
    Entity::agent(ActingAgent::saying("yes").with_info(|info| info.name = Some(name.into())))
}

fn registry(entities: impl IntoIterator<Item = Entity>) -> Registry {
    let registry = Registry::new();
    for entity in entities {
        registry.add(entity).unwrap();
    }
    registry
}

fn name(registry: &Registry, id: &str) -> Option<String> {
    registry.find(id).map(|info| info.name)
}

#[tokio::test]
async fn add_dev_ui_get_required_keyed_service_non_existent_throws_invalid_operation_exception() {
    assert!(Registry::new().load("non-existent").await.is_err());
}

#[tokio::test]
async fn add_dev_ui_invalid_resolution_error_message_is_informative() {
    let error = Registry::new().load("invalid-key-name").await.unwrap_err();
    assert!(error.to_string().contains("invalid-key-name"), "{error}");
}

/// Each workflow of the list can run, without an agent around it.
#[tokio::test]
async fn add_dev_ui_workflow_with_name_can_be_resolved_as_ai_agent() {
    let devui = DevUi::new().entity(Entity::workflow(sequential(None)).id("workflow"));
    let events = Site::new(devui).run("workflow", json!("go")).await;
    assert_eq!(types(&events).last(), Some(&"response.completed"));
}

#[tokio::test]
async fn add_dev_ui_multiple_workflows_with_name_can_be_resolved_as_ai_agent() {
    let entity = |id: &str| Entity::workflow(sequential(None)).id(id);
    let registry = registry([entity("workflow1"), entity("workflow2")]);
    let first = registry.load("workflow1").await.unwrap();
    let second = registry.load("workflow2").await.unwrap();
    assert!(!std::sync::Arc::ptr_eq(&first, &second));
}

/// A workflow without a name has the one of its first step.
#[test]
fn add_dev_ui_non_keyed_workflow_can_be_resolved_as_ai_agent() {
    let registry = registry([Entity::workflow(sequential(None))]);
    assert_eq!(name(&registry, "first").as_deref(), Some("first"));
}

#[test]
fn add_dev_ui_non_keyed_workflow_plus_keyed_workflow_can_be_resolved_as_ai_agent() {
    let standard = Entity::workflow(sequential(Some("standardname")));
    let keyed = Entity::workflow(sequential(Some("keyedname"))).id("keyed");
    let registry = registry([standard, keyed]);
    let name = |id| name(&registry, id);
    assert_eq!(name("standardname").as_deref(), Some("standardname"));
    assert_eq!(name("keyed").as_deref(), Some("keyedname"));
    assert_eq!(name("random-non-existing!!!"), None);
}

#[test]
fn add_dev_ui_agent_registered_with_different_key_can_be_resolved_by_key() {
    let registry = registry([agent("actual-agent-name").id("different-key")]);
    let name = name(&registry, "different-key");
    assert_eq!(name.as_deref(), Some("actual-agent-name"));
}

#[test]
fn add_dev_ui_keyed_and_standard_both_can_be_resolved() {
    let keyed = agent("keyed").id("keyed-registration");
    let registry = registry([agent("default"), keyed]);
    assert_eq!(name(&registry, "default").as_deref(), Some("default"));
    let keyed = name(&registry, "keyed-registration");
    assert_eq!(keyed.as_deref(), Some("keyed"));
}
