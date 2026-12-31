use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{ContinuationToken, JsonMap};
use agent_framework_core::{AgentExt as _, ChatOptions};
use agent_framework_testkit::{FakeClient, in_time, say};
use serde_json::{Value, json};

/// What a program needs to go on later is JSON: the token and the open options. The other options are code or settings of the agent.
#[tokio::test]
async fn json_serialization_roundtrips() {
    let token = json!({"response_id": "resp_1", "bytes": [1, 2, 3]});
    let extra = json!({"background": true});
    let own = json!({"key1": "value1", "key2": 42});
    let saved = json!({"token": token, "extra": extra, "own": own}).to_string();

    let loaded: Value = serde_json::from_str(&saved).unwrap();
    let map = |name: &str| -> JsonMap { serde_json::from_value(loaded[name].clone()).unwrap() };
    let token: ContinuationToken = serde_json::from_value(loaded["token"].clone()).unwrap();
    assert_eq!(serde_json::to_value(&token).unwrap(), loaded["token"]);

    let client = FakeClient::new([say("done")]);
    let agent = ChatAgent::builder(client.clone()).build().unwrap();
    let options = ChatOptions {
        continuation_token: Some(token.clone()),
        extra: map("extra"),
        additional_properties: map("own"),
        ..ChatOptions::default()
    };
    in_time(agent.run(()).options(options)).await.unwrap();
    let sent = client.requests().remove(0).options;
    assert_eq!(sent.continuation_token, Some(token));
    assert_eq!(sent.extra["background"], true);
    assert_eq!(sent.additional_properties, map("own"));
}
