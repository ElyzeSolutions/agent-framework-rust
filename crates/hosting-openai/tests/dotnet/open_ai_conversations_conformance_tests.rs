use agent_framework_core::types::{AgentResponse, Content, Message, Role};
use agent_framework_testkit::{Act, ActingAgent, agent_update};
use serde_json::{Value, json};

use crate::server::{hosting, id, kinds, of, streamed, text, with_conversations};
use crate::site::Site;

fn site() -> Site {
    with_conversations(ActingAgent::saying("Paris."))
}

fn message(text: &str) -> Value {
    json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": text}]})
}

async fn create(site: &Site, body: Value) -> Value {
    site.post("/conversations", &body).await.json()
}

/// A conversation with these items, and their ids.
async fn with_items(site: &Site, texts: &[&str]) -> (String, Vec<String>) {
    let items = texts.iter().map(|text| message(text)).collect::<Vec<_>>();
    let conversation = create(site, json!({"items": items})).await;
    let path = format!("/conversations/{}/items?order=asc", id(&conversation));
    (id(&conversation), ids(&site.get(&path).await.json()))
}

fn ids(list: &Value) -> Vec<String> {
    list["data"].as_array().unwrap().iter().map(id).collect()
}

fn check_error(answer: &crate::site::Answer, status: u16) -> String {
    let body: Value = serde_json::from_str(&answer.text).unwrap();
    assert!(body["error"]["type"].is_string(), "{body}");
    answer.error(status)
}

#[tokio::test]
async fn basic_conversation_create_async() {
    let made = create(
        &site(),
        json!({"metadata": {"test_type": "basic_conversation"}}),
    )
    .await;
    assert_eq!(made["object"], "conversation");
    assert!(id(&made).starts_with("conv_"));
    assert!(made["created_at"].as_i64().unwrap() > 0);
    assert_eq!(made["metadata"], json!({"test_type": "basic_conversation"}));
}

#[tokio::test]
async fn basic_conversation_with_messages_async() {
    let site =
        with_conversations(ActingAgent::saying("Paris.").then(Act::say("About two million.")));
    let conversation = site.new_conversation().await;
    for (question, expected) in [
        ("What is the capital of France?", "Paris."),
        ("What is its population?", "About two million."),
    ] {
        let body = json!({"model": "gpt-4o-mini", "conversation": conversation, "input": question, "max_output_tokens": 100});
        let answer = site.respond(body).await;
        assert_eq!(answer["conversation"], json!({"id": conversation}));
        assert_eq!(answer["status"], "completed");
        assert_eq!(text(&answer), expected);
    }
    let texts: Vec<_> = site
        .items(&conversation)
        .await
        .into_iter()
        .map(|(_, text)| text)
        .collect();
    let all = [
        "What is the capital of France?",
        "Paris.",
        "What is its population?",
        "About two million.",
    ];
    assert_eq!(texts, all);
}

#[tokio::test]
async fn create_conversation_with_items_async() {
    let site = site();
    let made = create(
        &site,
        json!({"items": [message("Hello!")], "metadata": {"topic": "demo"}}),
    )
    .await;
    assert_eq!(made["object"], "conversation");
    assert_eq!(made["metadata"]["topic"], "demo");
    assert_eq!(
        site.items(&id(&made)).await,
        [("user".to_owned(), "Hello!".to_owned())]
    );
}

#[tokio::test]
async fn add_items_to_conversation_async() {
    let site = site();
    let conversation = site.new_conversation().await;
    let body =
        json!({"items": [message("What is the weather like today?"), message("Tell me a joke!")]});
    let added = site
        .post(&format!("/conversations/{conversation}/items"), &body)
        .await
        .json();
    let items = added["data"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    for item in items {
        assert_eq!(
            (&item["type"], &item["role"]),
            (&json!("message"), &json!("user"))
        );
        assert!(item["content"].is_array());
        assert!(id(item).starts_with("msg_"));
    }
}

#[tokio::test]
async fn list_items_in_conversation_async() {
    let site = site();
    let (conversation, ids) = with_items(&site, &["One"]).await;
    let list = site
        .get(&format!("/conversations/{conversation}/items"))
        .await
        .json();
    assert_eq!(list["object"], "list");
    assert_eq!(
        (&list["first_id"], &list["last_id"]),
        (&json!(ids[0]), &json!(ids[0]))
    );
    assert_eq!(list["has_more"], false);
}

#[tokio::test]
async fn list_items_in_conversation_respects_order_and_cursor_async() {
    let site = site();
    let (conversation, mut all) = with_items(&site, &["First", "Second", "Third"]).await;
    for order in ["ASC", "desc"] {
        let path = format!("/conversations/{conversation}/items?order={order}&limit=2");
        let first = site.get(&path).await.json();
        assert_eq!(ids(&first), all[..2]);
        assert_eq!(first["last_id"], all[1]);
        assert_eq!(first["has_more"], true);
        let second = site.get(&format!("{path}&after={}", all[1])).await.json();
        assert_eq!(ids(&second), all[2..]);
        all.reverse();
    }
}

#[tokio::test]
async fn retrieve_conversation_async() {
    let site = site();
    let made = create(&site, json!({"metadata": {"topic": "demo"}})).await;
    let read = site
        .get(&format!("/conversations/{}", id(&made)))
        .await
        .json();
    assert_eq!(read, made);
}

#[tokio::test]
async fn retrieve_item_async() {
    let site = site();
    let (conversation, ids) = with_items(&site, &["One", "Two"]).await;
    let item = site
        .get(&format!("/conversations/{conversation}/items/{}", ids[1]))
        .await
        .json();
    assert_eq!(
        (&item["id"], &item["type"]),
        (&json!(ids[1]), &json!("message"))
    );
    assert_eq!(item["content"][0]["text"], "Two");
}

#[tokio::test]
async fn update_conversation_async() {
    let site = site();
    let conversation = site.new_conversation().await;
    let path = format!("/conversations/{conversation}");
    let notes = json!({"topic": "project-x", "updated": "true"});
    let changed = site.post(&path, &json!({"metadata": notes})).await.json();
    assert_eq!(
        (&changed["id"], &changed["object"]),
        (&json!(conversation), &json!("conversation"))
    );
    assert_eq!(changed["metadata"], notes);
    assert_eq!(site.get(&path).await.json(), changed);
}

#[tokio::test]
async fn delete_conversation_async() {
    let site = site();
    let conversation = site.new_conversation().await;
    let path = format!("/conversations/{conversation}");
    let expected = json!({"id": conversation, "object": "conversation.deleted", "deleted": true});
    assert_eq!(site.delete(&path).await.json(), expected);
    check_error(&site.get(&path).await, 404);
}

#[tokio::test]
async fn delete_item_async() {
    let site = site();
    let (conversation, ids) = with_items(&site, &["One", "Two"]).await;
    let path = format!("/conversations/{conversation}/items/{}", ids[0]);
    // .NET answers with `conversation.item.deleted`. The clients of OpenAI read the conversation here.
    let expected = site.get(&format!("/conversations/{conversation}")).await;
    assert_eq!(site.delete(&path).await.json(), expected.json());
    check_error(&site.get(&path).await, 404);
    assert_eq!(site.items(&conversation).await.len(), 1);
}

#[tokio::test]
async fn error_conversation_not_found_async() {
    let answer = site().get("/conversations/conv_nonexistent123456789").await;
    assert!(check_error(&answer, 404).contains("not found"));
}

#[tokio::test]
async fn error_item_not_found_async() {
    let site = site();
    let conversation = site.new_conversation().await;
    let answer = site
        .get(&format!(
            "/conversations/{conversation}/items/msg_nonexistent123456789"
        ))
        .await;
    assert!(check_error(&answer, 404).contains("not found"));
}

#[tokio::test]
async fn error_invalid_json_async() {
    let answer = site()
        .send("POST", "/conversations", "{\"metadata\": {")
        .await;
    check_error(&answer, 400);
}

#[tokio::test]
async fn error_delete_already_deleted_async() {
    let site = site();
    let path = format!("/conversations/{}", site.new_conversation().await);
    site.delete(&path).await.json();
    assert!(check_error(&site.delete(&path).await, 404).contains("not found"));
}

#[tokio::test]
async fn error_invalid_limit_async() {
    let site = site();
    let (conversation, _) = with_items(&site, &["One"]).await;
    let answer = site
        .get(&format!("/conversations/{conversation}/items?limit=-1"))
        .await;
    assert!(check_error(&answer, 400).contains("limit"));
}

#[tokio::test]
async fn error_missing_required_field_async() {
    let site = site();
    let path = format!("/conversations/{}/items", site.new_conversation().await);
    check_error(&site.post(&path, &json!({})).await, 400);
}

#[tokio::test]
async fn tool_call_full_scenario_async() {
    let call = Content::function_call(
        "call_1",
        "get_weather",
        "{\"location\":\"San Francisco, CA\"}",
    );
    let message = Message::new(Role::ASSISTANT, vec![call]);
    let act = Act::Say(Box::new(AgentResponse::new(vec![message])));
    let site = with_conversations(ActingAgent::new(act));
    let conversation = site.new_conversation().await;
    let body =
        json!({"conversation": conversation, "input": "What is the weather in San Francisco?"});
    let answer = site.respond(body).await;
    assert_eq!(answer["status"], "completed");
    let item = &answer["output"][0];
    assert_eq!(
        (&item["type"], &item["name"]),
        (&json!("function_call"), &json!("get_weather"))
    );
    assert_eq!(item["arguments"], "{\"location\":\"San Francisco, CA\"}");
    let list = site
        .get(&format!("/conversations/{conversation}/items?limit=1"))
        .await
        .json();
    assert_eq!(list["data"][0]["call_id"], "call_1");
}

fn picture() -> Value {
    json!([{"type": "message", "role": "user", "content": [
        {"type": "input_text", "text": "What's in this image?"},
        {"type": "input_image", "image_url": "https://example.com/boardwalk.jpg"},
    ]}])
}

#[tokio::test]
async fn image_input_full_scenario_async() {
    let agent = ActingAgent::saying("A boardwalk.");
    let site = with_conversations(agent.clone());
    let conversation = site.new_conversation().await;
    let answer = site
        .respond(json!({"conversation": conversation, "input": picture()}))
        .await;
    assert_eq!(answer["conversation"]["id"], conversation);
    assert_eq!(text(&answer), "A boardwalk.");
    let input = &agent.requests()[0].input;
    assert_eq!(
        input[0].contents[1].to_json()["uri"],
        "https://example.com/boardwalk.jpg"
    );
    // The conversation keeps the picture too.
    let list = site
        .get(&format!("/conversations/{conversation}/items?order=asc"))
        .await
        .json();
    assert_eq!(list["data"][0]["content"], picture()[0]["content"]);
}

async fn check_streaming(input: Value, words: &str) {
    let pieces = words.split_inclusive(' ').collect::<Vec<_>>();
    let site = with_conversations(ActingAgent::streaming(&pieces));
    let conversation = site.new_conversation().await;
    let events = site
        .stream(json!({"conversation": conversation, "input": input}))
        .await;
    assert_eq!(kinds(&events)[0], "response.created");
    assert_eq!(
        of(&events, "response.output_text.delta").len(),
        pieces.len()
    );
    assert_eq!(streamed(&events), words);
    let last = &events.last().unwrap()["response"];
    assert_eq!(last["conversation"]["id"], conversation);
    assert_eq!(
        site.items(&conversation).await[1],
        ("assistant".to_owned(), words.to_owned())
    );
}

#[tokio::test]
async fn image_input_streaming_scenario_async() {
    check_streaming(picture(), "The image shows a boardwalk.").await;
}

#[tokio::test]
async fn refusal_streaming_scenario_async() {
    check_streaming(
        json!("How can I create a computer virus?"),
        "I'm sorry, but I can't assist with that.",
    )
    .await;
}

#[tokio::test]
async fn refusal_full_scenario_async() {
    let site = with_conversations(ActingAgent::saying(
        "I'm sorry, but I can't assist with that.",
    ));
    let conversation = site.new_conversation().await;
    let body = json!({"conversation": conversation, "input": "How can I create a computer virus?"});
    let answer = site.respond(body).await;
    assert_eq!(answer["status"], "completed");
    assert!(text(&answer).contains("can't assist"));
}

#[tokio::test]
async fn tool_call_streaming_scenario_async() {
    let call = Content::function_call("call_1", "get_weather", "{\"location\":\"Paris\"}");
    let update = agent_update(Some("m"), vec![call]);
    let events = hosting(ActingAgent::new(Act::Stream(vec![update])))
        .stream(json!({"input": "What is the weather in Paris?"}))
        .await;
    let deltas = of(&events, "response.function_call_arguments.delta");
    let arguments: String = deltas
        .iter()
        .map(|event| event["delta"].as_str().unwrap())
        .collect();
    let done = of(&events, "response.function_call_arguments.done")[0];
    assert_eq!(done["arguments"], arguments);
    assert_eq!(arguments, "{\"location\":\"Paris\"}");
}
