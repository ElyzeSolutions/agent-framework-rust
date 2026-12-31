//! Approvals over the Responses API.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::Content;
use agent_framework_hosting::AgentState;
use agent_framework_hosting_openai::responses::ResponsesServer;
use agent_framework_testkit::{FakeClient, answer, say, tool};
use serde_json::json;

use crate::site::Site;

/// Two answers to one question would run the call two times.
#[tokio::test]
async fn an_approval_counts_one_time() {
    let call = Content::function_call("call-1", "get_weather", "{\"location\":\"Seattle\"}");
    let client = FakeClient::new([answer(vec![call]), say("Decision processed")]);
    let weather = tool("get_weather", &["location"], |_| "Sunny".to_owned()).needs_approval();
    let agent = ChatAgent::builder(client).tools(weather.clone());
    let server = ResponsesServer::new(AgentState::new(agent.build().unwrap()));
    let site = Site::new(|rule, limits| server.router(rule, limits));

    let body = json!({"input": "What is the weather?"});
    let asked = site.post("/responses", &body).await.json();
    let output = asked["output"].as_array().unwrap();
    let question = output
        .iter()
        .find(|item| item["type"] == "mcp_approval_request")
        .unwrap();
    let decision = json!([{
        "type": "mcp_approval_response",
        "approval_request_id": question["id"],
        "approve": true,
    }]);
    let body = json!({"input": decision, "previous_response_id": asked["id"]});
    let (first, second) = tokio::join!(
        site.post("/responses", &body),
        site.post("/responses", &body)
    );
    let mut statuses = [first.status, second.status];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 400]);
    site.post("/responses", &body).await.error(400);
    assert_eq!(weather.call_count(), 1);

    // Without an answer the caller can still go on beside it.
    let body = json!({"input": "Never mind", "previous_response_id": asked["id"]});
    assert_eq!(site.post("/responses", &body).await.status, 200);
}
