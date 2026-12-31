use serde_json::{Value, json};

use super::json_request;
use crate::host::{Echo, Host};

#[tokio::test]
async fn test_entity_handles_agent_error() {
    let host = Host::of(Echo::failing("TestAgent"));
    let request = json_request(&json!({"message": "Test message"}));

    let reply = host.run("TestAgent", &request).await;

    assert_eq!(reply.status, 500);
    let body: Value = serde_json::from_str(&reply.body).unwrap();
    assert_eq!(body["status"], "error");
    let messages = body["agentResponse"]["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0]["contents"][0]["type"], "error");
    assert!(body["errorCode"].is_string());
    assert_eq!(body["errorCode"], messages[0]["contents"][0]["error_code"]);
}
