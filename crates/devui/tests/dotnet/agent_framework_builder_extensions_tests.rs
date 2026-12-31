//! Agent servers and the names of their agents. Aspire keeps them as notes at a resource, and here the screen lists them.

use agent_framework_devui::{Backend, Gather, KnownEntity};
use agent_framework_testkit::{FakeTransport, HttpReply};
use serde_json::{Value, json};

use crate::front::{Front, agreeing};

fn server(name: &str, agents: impl IntoIterator<Item = KnownEntity>) -> Backend {
    let backend = Backend::with_transport(name, agreeing()).unwrap();
    agents.into_iter().fold(backend, Backend::entity)
}

/// What the screen lists.
async fn listed(backends: impl IntoIterator<Item = Backend>) -> Vec<Value> {
    let gather = backends.into_iter().fold(Gather::new(), Gather::backend);
    let answer = Front::new(gather).get("/v1/entities").await.json();
    answer["entities"].as_array().unwrap().clone()
}

fn ids(entities: &[Value]) -> Vec<&str> {
    let ids = entities.iter().map(|one| one["id"].as_str().unwrap());
    ids.collect()
}

#[tokio::test]
async fn with_agent_service_with_agents_uses_provided_agents() {
    let agents = [
        KnownEntity::new("agent1").description("First agent"),
        KnownEntity::new("agent2").description("Second agent"),
    ];
    let entities = listed([server("multi-agent-service", agents)]).await;
    let expected = ["multi-agent-service/agent1", "multi-agent-service/agent2"];
    assert_eq!(ids(&entities), expected);
}

#[tokio::test]
async fn with_agent_service_with_entity_id_prefix_uses_provided_prefix() {
    let entities = listed([server("custom-prefix", [KnownEntity::new("writer")])]).await;
    assert_eq!(ids(&entities), ["custom-prefix/writer"]);
    assert_eq!(entities[0]["_backend"], "custom-prefix");
    assert_eq!(entities[0]["_original_id"], "writer");
}

#[tokio::test]
async fn with_agent_service_multiple_calls_adds_multiple_annotations() {
    let writer = server("writer-agent", [KnownEntity::new("writer")]);
    let editor = server("editor-agent", [KnownEntity::new("editor")]);
    let entities = listed([writer, editor]).await;
    assert_eq!(
        ids(&entities),
        ["writer-agent/writer", "editor-agent/editor"]
    );
}

#[tokio::test]
async fn with_agent_service_agent_with_description_preserves_description() {
    let agent = KnownEntity::new("writer").description("Writes creative stories");
    let entities = listed([server("writer-agent", [agent])]).await;
    assert_eq!(entities[0]["description"], "Writes creative stories");
}

#[tokio::test]
async fn with_agent_service_custom_agent_properties_are_preserved() {
    let agent = KnownEntity::new("custom-agent").name("Custom Display Name");
    let agent = agent.workflow().framework("custom_framework");
    let entities = listed([server("custom-service", [agent])]).await;
    assert_eq!(
        entities,
        [json!({
            "id": "custom-service/custom-agent",
            "type": "workflow",
            "name": "Custom Display Name",
            "description": null,
            "framework": "custom_framework",
            "_original_id": "custom-agent",
            "_backend": "custom-service",
        })]
    );
}

/// Without names of the program the server itself says which agents it has.
#[tokio::test]
async fn with_agent_service_empty_agents_array_uses_empty_array() {
    let list = json!({ "entities": [{ "id": "writer", "name": "Writer" }] });
    let service = FakeTransport::new().reply(HttpReply::json(&list));
    let backend = Backend::with_transport("writer-agent", service.clone());
    let entities = listed([backend.unwrap()]).await;
    assert_eq!(service.paths(), ["GET v1/entities"]);
    assert_eq!(ids(&entities), ["writer-agent/writer"]);
}

#[tokio::test]
async fn with_agent_service_same_service_to_multiple_dev_ui_works() {
    let service = server("shared-agent", [KnownEntity::new("shared")]);
    for _ in 0..2 {
        let entities = listed([service.clone()]).await;
        assert_eq!(ids(&entities), ["shared-agent/shared"]);
    }
}

#[tokio::test]
async fn with_agent_service_different_prefixes_to_different_dev_ui_works() {
    let service = agreeing();
    for prefix in ["prefix1", "prefix2"] {
        let backend = Backend::with_transport(prefix, service.clone()).unwrap();
        let entities = listed([backend.entity(KnownEntity::new("writer"))]).await;
        assert_eq!(ids(&entities), [format!("{prefix}/writer")]);
    }
}
