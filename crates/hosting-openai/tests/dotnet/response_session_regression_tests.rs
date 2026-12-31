use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::Content;
use agent_framework_hosting::AgentState;
use agent_framework_hosting_openai::responses::ResponsesServer;
use agent_framework_testkit::{Act, FakeClient, ScriptedAgent, agent_update, answer, say, tool};
use serde_json::json;
use tokio::sync::Semaphore;

use crate::server::{id, site_of, text};

fn decision(question: &str) -> serde_json::Value {
    json!([{"type": "mcp_approval_response", "approval_request_id": question, "approve": true}])
}

#[tokio::test]
async fn approval_continuation_transient_agent_uses_stable_registration_identity_async() {
    let call = Content::function_call("call-1", "get_weather", "{}");
    let client = FakeClient::new([answer(vec![call]), say("Done")]);
    let weather = tool("get_weather", &[], |_| "Sunny".to_owned()).needs_approval();
    let made = Arc::new(AtomicUsize::new(0));
    let (model, own, count) = (client.clone(), weather.clone(), Arc::clone(&made));
    // Each request gets a new agent, and each one has a new id.
    let state = AgentState::from_factory_each_time("weather", move || {
        count.fetch_add(1, Ordering::SeqCst);
        let agent = ChatAgent::builder(model.clone()).tools(own.clone()).build();
        std::future::ready(agent)
    });
    let site = site_of(&ResponsesServer::new(state));

    let asked = site.respond(json!({"input": "Hi"})).await;
    let question = asked["output"].as_array().unwrap().last().unwrap();
    let input = decision(question["id"].as_str().unwrap());
    let body = json!({"input": input, "previous_response_id": id(&asked)});
    assert_eq!(text(&site.respond(body).await), "Done");
    assert_eq!((weather.call_count(), client.calls()), (1, 2));
    assert_eq!(made.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn streaming_approval_requires_terminal_event_before_continuation_async() {
    let gate = Arc::new(Semaphore::new(0));
    let call = Content::function_call("call-1", "get_weather", "{}");
    let asks = vec![agent_update(
        Some("m"),
        vec![Content::approval_request("request-1", call)],
    )];
    let act = Act::Gate(asks, Arc::clone(&gate), Box::new(Act::Stream(Vec::new())));
    let agent = ScriptedAgent::new(act).then(Act::say("Done"));
    let site = site_of(&ResponsesServer::new(AgentState::new(agent.clone())));

    let first = {
        let site = site.clone();
        tokio::spawn(async move {
            site.stream(json!({"input": "Hi", "conversation": "c"}))
                .await
        })
    };
    agent.until_open(1).await;
    // The run did not end, so there is nothing to answer yet. The second request has to wait for the first one.
    let second = {
        let site = site.clone();
        let body = json!({"input": decision("request-1"), "conversation": "c"});
        tokio::spawn(async move { site.respond(body).await })
    };
    tokio::task::yield_now().await;
    assert_eq!(agent.requests().len(), 1);

    gate.add_permits(1);
    let events = first.await.unwrap();
    assert_eq!(events.last().unwrap()["type"], "response.completed");
    assert_eq!(text(&second.await.unwrap()), "Done");
}
