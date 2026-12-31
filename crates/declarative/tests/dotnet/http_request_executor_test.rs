//! What the answer of a server becomes in the state.

use agent_framework_declarative::WorkflowFactory;
use serde_json::json;

use crate::support::flow::Flow;
use crate::support::http::Stub;

#[tokio::test]
async fn http_get_returns_json_array_async() {
    let factory = WorkflowFactory::new().http_request_handler(Stub::ok("[1,2,3]"));
    let action = json!({
        "kind": "HttpRequestAction",
        "url": "https://api.example.com/data",
        "response": "Local.Result",
    });
    let flow = Flow::with(factory, json!({"actions": [action]}));
    let ran = flow.run(json!({})).await;
    assert_eq!(ran.get("Local.Result"), &json!([1, 2, 3]));
}
