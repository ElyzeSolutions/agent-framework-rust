use agent_framework_hosting::scoped_session_key;
use agent_framework_testkit::ActingAgent;
use serde_json::{Value, json};

use crate::server::{id, with_conversations};
use crate::site::Site;

/// The same server for two people, and a conversation of the first one with one item.
struct Two {
    ana: Site,
    ben: Site,
    conversation: String,
    item: String,
}

impl Two {
    async fn new() -> Self {
        let ana = with_conversations(ActingAgent::saying("Ok"));
        let ben = Site {
            person: "ben",
            ..ana.clone()
        };
        let conversation = create(&ana).await;
        let path = format!("/conversations/{conversation}/items");
        let added = ana.post(&path, &items("Of Ana")).await.json();
        Self {
            ana,
            ben,
            conversation,
            item: id(&added["data"][0]),
        }
    }

    fn path(&self) -> String {
        format!("/conversations/{}", self.conversation)
    }
}

async fn create(site: &Site) -> String {
    let body = json!({"metadata": {"agent_id": "agent"}});
    id(&site.post("/conversations", &body).await.json())
}

fn items(text: &str) -> Value {
    json!({"items": [{"type": "message", "role": "user", "content": text}]})
}

async fn listed(site: &Site) -> Vec<String> {
    let list = site.get("/conversations?agent_id=agent").await.json();
    list["data"].as_array().unwrap().iter().map(id).collect()
}

#[tokio::test]
async fn list_conversations_by_agent_does_not_leak_another_callers_conversations_async() {
    let two = Two::new().await;
    let other = create(&two.ben).await;
    assert_eq!(listed(&two.ana).await, [two.conversation.as_str()]);
    assert_eq!(listed(&two.ben).await, [other]);
}

#[tokio::test]
async fn agent_conversation_index_remove_conversation_uses_the_scoped_conversation_id_async() {
    let two = Two::new().await;
    let other = create(&two.ben).await;
    two.ana.delete(&two.path()).await.json();
    let rest = listed(&two.ana).await;
    assert!(rest.is_empty(), "{rest:?}");
    assert_eq!(listed(&two.ben).await, [other]);
}

#[tokio::test]
async fn get_conversation_by_another_caller_is_not_found_async() {
    let two = Two::new().await;
    two.ben.get(&two.path()).await.error(404);
    two.ana.get(&two.path()).await.json();
}

#[tokio::test]
async fn delete_conversation_by_another_caller_does_not_remove_the_owners_conversation_async() {
    let two = Two::new().await;
    two.ben.delete(&two.path()).await.error(404);
    two.ana.get(&two.path()).await.json();
}

#[tokio::test]
async fn update_conversation_by_another_caller_does_not_modify_the_owners_conversation_async() {
    let two = Two::new().await;
    let changed = json!({"metadata": {"agent_id": "stolen"}});
    two.ben.post(&two.path(), &changed).await.error(404);
    let own = two.ana.get(&two.path()).await.json();
    assert_eq!(own["metadata"]["agent_id"], "agent");
}

#[tokio::test]
async fn create_conversation_item_by_another_caller_does_not_reach_the_owners_conversation_async() {
    let two = Two::new().await;
    let path = format!("{}/items", two.path());
    two.ben.post(&path, &items("Of Ben")).await.error(404);
    assert_eq!(two.ana.items(&two.conversation).await.len(), 1);
}

#[tokio::test]
async fn list_conversation_items_by_another_caller_is_not_found_async() {
    let two = Two::new().await;
    two.ben
        .get(&format!("{}/items", two.path()))
        .await
        .error(404);
}

#[tokio::test]
async fn get_and_delete_conversation_item_by_another_caller_do_not_reach_the_owners_item_async() {
    let two = Two::new().await;
    let path = format!("{}/items/{}", two.path(), two.item);
    two.ben.get(&path).await.error(404);
    two.ben.delete(&path).await.error(404);
    assert_eq!(two.ana.get(&path).await.json()["id"], two.item);
}

#[tokio::test]
async fn identifiers_returned_on_the_wire_are_not_prefixed_with_the_isolation_key_async() {
    let two = Two::new().await;
    assert!(two.conversation.starts_with("conv_") && !two.conversation.contains("ana"));
    let text = two.ana.get(&two.path()).await.text;
    assert!(!text.contains("ana"), "{text}");
}

#[test]
fn isolation_keys_containing_separators_do_not_collide() {
    let first = scoped_session_key("a", "::b").unwrap();
    assert_ne!(first, scoped_session_key("a::", "b").unwrap());
}

#[tokio::test]
async fn pre_scoped_identifier_supplied_by_another_caller_does_not_bypass_isolation_async() {
    let two = Two::new().await;
    let crafted = format!("/conversations/ana::{}", two.conversation);
    for site in [&two.ana, &two.ben] {
        site.get(&crafted).await.error(404);
    }
}

#[tokio::test]
async fn when_isolation_is_configured_but_caller_is_unauthenticated_the_request_fails_async() {
    let two = Two::new().await;
    let request = http::Request::builder()
        .method("POST")
        .uri("/v1/conversations");
    let request = request
        .header("content-type", "application/json")
        .body("{}".to_owned())
        .unwrap();
    let answer = tower_service::Service::call(&mut two.ana.router.clone(), request)
        .await
        .unwrap();
    assert_eq!(answer.status(), 401);
}

#[tokio::test]
async fn when_isolation_is_configured_but_name_identifier_is_missing_the_request_fails_async() {
    let nobody = Site {
        person: "",
        ..with_conversations(ActingAgent::saying("Ok"))
    };
    nobody.post("/conversations", &json!({})).await.error(401);
}
