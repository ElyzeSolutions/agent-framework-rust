//! The routes of the server.

use agent_framework_core::types::{Content, Error, ErrorKind};
use agent_framework_devui::{DevUi, Entity, Mode};
use agent_framework_testkit::{Act, ActingAgent, FakeClient, Logs, agent_update};
use agent_framework_workflows::{CheckpointStorage as _, WorkflowCheckpoint};
use serde_json::json;

use crate::helpers::{entities, error_of, loader, mock_site};
use crate::site::{Site, of_type, types};

fn folder_site() -> (Site, tempfile::TempDir) {
    let folder = entities();
    let devui = DevUi::new().folder(folder.path(), loader(&FakeClient::default()));
    (Site::new(devui), folder)
}

#[tokio::test]
async fn test_server_health_endpoint() {
    let (site, _folder) = folder_site();
    let health = site.get("/health").await.json();
    assert_eq!(health["status"], "healthy");
    assert_eq!(health["entities_count"], 2);
}

#[tokio::test]
async fn test_server_entities_endpoint() {
    let (site, _folder) = folder_site();
    let list = site.get("/v1/entities").await.json();
    let list = list["entities"].as_array().unwrap();
    let agents: Vec<_> = list.iter().filter(|one| one["type"] == "agent").collect();
    assert_eq!(agents.len(), 1);
    assert_eq!(agents[0]["id"], "weather_agent");
    assert_eq!(agents[0]["name"], "Weather Agent");
}

#[tokio::test]
async fn test_server_execution_sync() {
    let (site, _folder) = folder_site();
    let order = json!({
        "metadata": { "entity_id": "weather_agent" },
        "input": "San Francisco",
        "stream": false,
    });
    let response = site.post("/v1/responses", &order).await.json();
    assert_eq!(response["model"], "devui");
    let text = &response["output"][0]["content"][0]["text"];
    assert_eq!(text, "test response - San Francisco");
}

#[tokio::test]
async fn test_server_execution_streaming() {
    let (site, _folder) = folder_site();
    let events = site.run("weather_agent", json!("New York")).await;
    assert_eq!(events[0]["type"], "response.created");
    assert_eq!(events.last().unwrap()["type"], "response.completed");
}

#[tokio::test]
async fn test_stream_execution_emits_one_failed_terminal_event_with_partial_output() {
    let part = agent_update(Some("msg-1"), vec![Content::text("Partial output")]);
    let error = Error::new(ErrorKind::ChatClient, "failed after output");
    let agent = ActingAgent::new(Act::Break(vec![part], error));
    let site = Site::new(DevUi::new().entity(Entity::agent(agent).id("failed")));
    let events = site.run("failed", json!("hello")).await;
    let ends = ["response.failed", "response.completed"];
    let kinds = types(&events)
        .into_iter()
        .filter(|kind| ends.contains(kind));
    assert_eq!(kinds.collect::<Vec<_>>(), ["response.failed"]);
    let response = &of_type(&events, "response.failed")[0]["response"];
    assert_eq!(response["status"], "failed");
    assert_eq!(response["error"]["message"], "failed after output");
    assert_eq!(
        response["output"][0]["content"][0]["text"],
        "Partial output"
    );
}

#[test]
fn test_configuration() {
    let folder = entities();
    let devui = DevUi::new().folder(folder.path(), loader(&FakeClient::default()));
    let server = devui.port(9000).host("localhost").build().unwrap();
    assert_eq!(server.address(), "http://localhost:9000");
    assert_eq!(server.runner().registry.list().len(), 2);
}

#[tokio::test]
async fn test_ui_mode_configuration() {
    for (mode, word) in [(Mode::Developer, "developer"), (Mode::User, "user")] {
        let site = Site::new(DevUi::new().mode(mode));
        assert_eq!(site.get("/meta").await.json()["ui_mode"], word);
    }
}

#[tokio::test]
async fn test_api_restrictions_in_user_mode() {
    let developer = Site::new(DevUi::new());
    let user = Site::new(DevUi::new().mode(Mode::User));
    for site in [&developer, &user] {
        assert_eq!(site.get("/health").await.status, 200);
        assert_eq!(site.get("/v1/entities").await.status, 200);
        assert_eq!(site.get("/v1/entities/test_agent/info").await.status, 404);
        assert_eq!(site.post("/v1/conversations", &json!({})).await.status, 200);
        let order = json!({ "model": "test_agent", "input": "Hello" });
        assert_eq!(site.post("/v1/responses", &order).await.status, 400);
    }
    let reload = "/v1/entities/test_agent/reload";
    assert_eq!(developer.post(reload, &json!({})).await.status, 404);
    let refused = [
        user.post(reload, &json!({})).await,
        user.get("/v1/deployments").await,
        user.get("/v1/deployments/test-id").await,
        user.ask("DELETE", "/v1/deployments/test-id").await,
        user.post("/v1/deployments", &json!({})).await,
        user.post("/v1/entities/test_agent/deploy", &json!({}))
            .await,
    ];
    for reply in refused {
        let error = error_of(&reply, 403);
        let text = error["detail"]["error"]["message"].as_str().unwrap();
        assert!(text.contains("developer mode"), "{text}");
    }
}

#[tokio::test]
async fn test_checkpoint_api_endpoints() {
    let site = mock_site();
    let id = site.conversation().await;
    let conversation = site.server.runner().conversations.get(&id).unwrap();
    let mut checkpoint = WorkflowCheckpoint::new("test_workflow", "test_graph_hash");
    checkpoint.checkpoint_id = "test_checkpoint_1".to_owned();
    checkpoint.iteration_count = 1;
    let storage = conversation.checkpoints();
    storage.save(&checkpoint).await.unwrap();

    let path = format!("/v1/conversations/{id}/items");
    let items = site.get(&path).await.json();
    let item = &items["data"][0];
    assert_eq!(item["id"], "checkpoint_test_checkpoint_1");
    assert_eq!(item["type"], "checkpoint");
    assert_eq!(item["workflow_name"], "test_workflow");

    let place = format!("{path}/checkpoint_test_checkpoint_1");
    assert_eq!(site.ask("DELETE", &place).await.json()["deleted"], true);
    assert_eq!(site.get(&path).await.json()["data"], json!([]));
    assert_eq!(site.ask("DELETE", &place).await.status, 404);
}

#[tokio::test]
async fn test_unsupported_conversation_item_content_returns_client_error() {
    let site = mock_site();
    let id = site.conversation().await;
    let path = format!("/v1/conversations/{id}/items");
    let item = |role: &str, content: serde_json::Value| json!({ "items": [{ "type": "message", "role": role, "content": content }] });
    let video = json!([{ "type": "input_video", "input_video": "data:video/mp4;base64,AAAA" }]);
    let refused = site.post(&path, &item("user", video)).await;
    let error = error_of(&refused, 400);
    assert!(
        error["detail"]
            .as_str()
            .unwrap()
            .contains("supported content")
    );

    let refused = site.post(&path, &item("bogus", json!("hi"))).await;
    let error = error_of(&refused, 400);
    assert!(
        error["detail"]
            .as_str()
            .unwrap()
            .contains("unsupported role")
    );
    assert_eq!(site.get(&path).await.json()["data"], json!([]));

    let roles = ["developer", "system", "user", "assistant"];
    for role in roles {
        site.post(&path, &item(role, json!("msg"))).await.json();
    }
    let items = site.get(&path).await.json();
    let items = items["data"].as_array().unwrap().iter();
    let read: Vec<_> = items.map(|item| item["role"].as_str().unwrap()).collect();
    assert_eq!(read, roles);

    let missing = "/v1/conversations/does-not-exist/items";
    let reply = site.post(missing, &item("user", json!("hello"))).await;
    assert_eq!(reply.status, 404);
}

#[tokio::test]
async fn test_responses_endpoint_does_not_log_request_content() {
    let logs = Logs::start();
    let site = mock_site();
    let order = json!({
        "input": "private-input-marker",
        "metadata": { "entity_id": "mock", "private_value": "private-metadata-marker" },
        "stream": false,
    });
    assert_eq!(site.post("/v1/responses", &order).await.status, 200);
    let lines = logs.texts().join("\n");
    assert!(lines.contains("Extracted entity_id"), "{lines}");
    assert!(lines.contains("mock"), "{lines}");
    assert!(!lines.contains("private-"), "{lines}");
}
