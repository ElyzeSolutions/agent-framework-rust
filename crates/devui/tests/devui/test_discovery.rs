//! Python: `devui/tests/devui/test_discovery.py`.

use std::path::Path;
use std::sync::Arc;

use agent_framework_devui::entity::{EntityBody, EntitySource, Registry};
use agent_framework_devui::{Entity, EntityInfo, EntityKind};
use agent_framework_testkit::FakeClient;

use crate::helpers::{GREETING_WORKFLOW, WEATHER_AGENT, entities, loader, mock_agent, write};

fn registry(folder: &Path) -> Registry {
    let loader = loader(&FakeClient::default());
    Registry::from_folder(folder, Arc::new(loader)).unwrap()
}

fn all_of(folder: &Path, kind: EntityKind) -> Vec<EntityInfo> {
    let all = registry(folder).list().into_iter();
    all.filter(|info| info.kind == kind).collect()
}

fn executors(entity: &Entity) -> usize {
    match entity.body() {
        EntityBody::Workflow(workflow) => workflow.graph().executors().len(),
        EntityBody::Agent(_) => panic!("it is an agent"),
    }
}

#[test]
fn test_discover_agents() {
    let folder = entities();
    let agents = all_of(folder.path(), EntityKind::Agent);
    assert_eq!(agents.len(), 1);
    assert_eq!(agents[0].id, "weather_agent");
    assert_eq!(agents[0].name, "Weather Agent");
    assert!(agents[0].description.is_some());
}

#[test]
fn test_discover_workflows() {
    let folder = entities();
    let workflows = all_of(folder.path(), EntityKind::Workflow);
    assert_eq!(workflows.len(), 1);
    assert_eq!(workflows[0].id, "greeting");
    assert_eq!(workflows[0].name, "Greeting");
    assert!(workflows[0].description.is_some());
}

#[test]
fn test_empty_directory() {
    let folder = tempfile::tempdir().unwrap();
    assert_eq!(registry(folder.path()).list().len(), 0);
}

/// Only a file that is a definition counts, in each way in which YAML can write one.
#[test]
fn test_discover_file_entity_with_annotated_export() {
    let folder = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| write(folder.path(), name, text);
    write("typed_agent.yaml", WEATHER_AGENT);
    write(
        "quoted_agent.yml",
        "\"kind\": \"Prompt\"\n\"name\": \"Quoted\"\n",
    );
    write("json_agent.yaml", r#"{ "kind": "Prompt", "name": "Json" }"#);
    write(
        "no_kind.yaml",
        "name: Weather Agent\ninstructions: Say it.\n",
    );
    write("inner.yaml", "parts:\n  - kind: Prompt\n    name: Inner\n");
    write("in_a_text.yaml", "text: |\n  kind: Prompt\n  name: Text\n");
    write("no_yaml.yaml", "kind: [Prompt\n");
    write("agent.txt", WEATHER_AGENT);
    let all = registry(folder.path()).list().into_iter();
    let ids: Vec<String> = all.map(|info| info.id).collect();
    assert_eq!(ids, ["json_agent", "quoted_agent", "typed_agent"]);
}

/// Before the first use the screen knows only the names of the files. Afterwards it knows everything.
#[tokio::test]
async fn test_discovery_accepts_agents_with_only_run() {
    let folder = tempfile::tempdir().unwrap();
    // With both files, nobody knows what it is before somebody loads it.
    let small = "kind: Prompt\nname: Small One\n";
    write(folder.path(), "small_agent/agent.yaml", small);
    write(
        folder.path(),
        "small_agent/workflow.yaml",
        GREETING_WORKFLOW,
    );
    let registry = registry(folder.path());
    let all = registry.list();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].id, "small_agent");
    assert_eq!(all[0].kind, EntityKind::Unknown);
    registry.load("small_agent").await.unwrap();
    let info = registry.find("small_agent").unwrap();
    assert_eq!(info.kind, EntityKind::Agent);
    assert_eq!(info.name, "Small One");
}

#[tokio::test]
async fn test_lazy_loading() {
    let folder = tempfile::tempdir().unwrap();
    let id = "test_workflow";
    write(
        folder.path(),
        "test_workflow/workflow.yaml",
        GREETING_WORKFLOW,
    );
    let registry = registry(folder.path());
    let all = registry.list();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].id, id);
    assert_eq!(all[0].kind, EntityKind::Workflow);
    assert!(registry.loaded(id).is_none());
    let first = registry.load(id).await.unwrap();
    assert!(Arc::ptr_eq(&first, &registry.loaded(id).unwrap()));
    let second = registry.load(id).await.unwrap();
    assert!(Arc::ptr_eq(&first, &second));
}

#[test]
fn test_type_detection() {
    let folder = tempfile::tempdir().unwrap();
    write(
        folder.path(),
        "my_workflow/workflow.yaml",
        GREETING_WORKFLOW,
    );
    write(folder.path(), "my_agent/agent.yaml", WEATHER_AGENT);
    write(folder.path(), "my_thing/agent.yaml", WEATHER_AGENT);
    write(folder.path(), "my_thing/workflow.yaml", GREETING_WORKFLOW);
    let registry = registry(folder.path());
    let kind = |id: &str| registry.find(id).unwrap().kind;
    assert_eq!(kind("my_workflow"), EntityKind::Workflow);
    assert_eq!(kind("my_agent"), EntityKind::Agent);
    assert_eq!(kind("my_thing"), EntityKind::Unknown);
}

#[tokio::test]
async fn test_hot_reload() {
    let folder = tempfile::tempdir().unwrap();
    let (id, file) = ("test_workflow", "test_workflow/workflow.yaml");
    write(folder.path(), file, GREETING_WORKFLOW);
    let registry = registry(folder.path());
    let first = registry.load(id).await.unwrap();
    let more = "    - kind: SendActivity\n      id: say_bye\n      activity: Bye\n";
    write(folder.path(), file, &format!("{GREETING_WORKFLOW}{more}"));
    let second = registry.load(id).await.unwrap();
    assert!(Arc::ptr_eq(&first, &second));
    assert!(registry.invalidate(id));
    let third = registry.load(id).await.unwrap();
    assert_eq!(executors(&third), executors(&first) + 1);
}

#[tokio::test]
async fn test_in_memory_entities_bypass_lazy_loading() {
    let registry = Registry::new();
    let id = registry.add(mock_agent("test", "Test", "hi")).unwrap();
    let info = registry.find(&id).unwrap();
    assert_eq!(info.source, EntitySource::InMemory);
    let kept = registry.loaded(&id).unwrap();
    let loaded = registry.load(&id).await.unwrap();
    assert!(Arc::ptr_eq(&kept, &loaded));
}
