use agent_framework_hosting::{AgentState, Agents};
use agent_framework_hosting_openai::responses::ResponsesServer;
use agent_framework_testkit::ScriptedAgent;
use serde_json::{Value, json};

use crate::server::{kinds, site_of, streamed, text};
use crate::site::Site;

fn site() -> Site {
    let mut agents = Agents::new();
    for (name, words) in [("one", "I am one"), ("two", "I am two")] {
        let agent = ScriptedAgent::saying(words).with_info(|info| info.name = Some(name.into()));
        agents = agents.with(AgentState::new(agent)).unwrap();
    }
    site_of(&ResponsesServer::choosing(agents))
}

async fn error(body: Value) -> Value {
    let answer = site().post("/responses", &body).await;
    assert_eq!(answer.status, 400);
    serde_json::from_str::<Value>(&answer.text).unwrap()["error"].clone()
}

#[tokio::test]
async fn create_response_streaming_with_agent_name_property_resolves_correct_agent_async() {
    let events = site()
        .stream(json!({"input": "Hi", "agent": {"name": "two"}}))
        .await;
    assert_eq!(streamed(&events), "I am two");
    assert_eq!(kinds(&events)[0], "response.created");
    assert_eq!(kinds(&events).last(), Some(&"response.completed"));
}

#[tokio::test]
async fn create_response_with_agent_name_property_resolves_correct_agent_async() {
    let answer = site()
        .respond(json!({"input": "Hi", "agent": {"name": "two"}}))
        .await;
    assert_eq!(answer["status"], "completed");
    assert_eq!(text(&answer), "I am two");
}

#[tokio::test]
async fn create_response_with_multiple_agents_resolves_correct_agent_async() {
    let site = site();
    for (name, words) in [("one", "I am one"), ("two", "I am two")] {
        let answer = site
            .respond(json!({"input": "Hi", "agent": {"name": name}}))
            .await;
        assert_eq!(text(&answer), words);
    }
}

#[tokio::test]
async fn create_response_with_metadata_entity_id_resolves_correct_agent_async() {
    let body = json!({"input": "Hi", "metadata": {"entity_id": "two"}});
    assert_eq!(text(&site().respond(body).await), "I am two");
}

#[tokio::test]
async fn create_response_with_non_existent_agent_returns_not_found_async() {
    let error = error(json!({"input": "Hi", "agent": {"name": "non-existent-agent"}})).await;
    let message = error["message"].as_str().unwrap();
    assert!(message.contains("non-existent-agent") && message.contains("not found"));
}

#[tokio::test]
async fn create_response_without_agent_or_model_returns_bad_request_async() {
    let error = error(json!({"input": "Hi"})).await;
    assert_eq!(error["code"], "missing_required_parameter");
}

#[tokio::test]
async fn create_response_with_model_only_returns_bad_request_async() {
    let error = error(json!({"input": "Hi", "model": "one"})).await;
    assert_eq!(error["code"], "missing_required_parameter");
}

#[tokio::test]
async fn create_response_with_both_agent_and_model_uses_agent_name_async() {
    let body = json!({"input": "Hi", "agent": {"name": "one"}, "model": "two"});
    assert_eq!(text(&site().respond(body).await), "I am one");
}

#[tokio::test]
async fn create_response_agent_resolution_streaming_and_non_streaming_both_work_async() {
    let (site, body) = (site(), json!({"input": "Hi", "agent": {"name": "one"}}));
    assert_eq!(text(&site.respond(body.clone()).await), "I am one");
    assert_eq!(streamed(&site.stream(body).await), "I am one");
}

#[tokio::test]
async fn create_response_with_agent_name_response_includes_agent_field_async() {
    let answer = site()
        .respond(json!({"input": "Hi", "agent": {"name": "one"}}))
        .await;
    assert_eq!(answer["agent"]["name"], "one");
}
