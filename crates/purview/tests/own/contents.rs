//! Files in a message. A mistake in the coding must not hide the bytes from the check.

use agent_framework_core::types::{Content, Message, Role};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use crate::support::{Answers, Graph, USER, person, settings, upload};

async fn sent(uri: &str) -> Vec<Value> {
    let file: Content = serde_json::from_value(json!({"type": "data", "uri": uri})).unwrap();
    let graph = Graph::new(Answers::default());
    let processor = graph.processor(&person(USER), settings());
    let message = Message::new(Role::USER, vec![file]);
    upload(&processor, &[message]).await.unwrap();
    graph.contents()
}

#[tokio::test]
async fn a_file_with_a_small_mistake_in_its_coding_is_still_read() {
    // `>>>???` has the letters `+` and `/` in base64.
    let expected = STANDARD.encode(">>>???a");
    for data in [
        "Pj4+Pz8/YQ==",
        "Pj4+Pz8/YQ",
        "Pj4-Pz8_YQ",
        "Pj4%2BPz8%2FYQ%3D%3D",
        "Pj4+\r\n Pz8/YQ==",
    ] {
        let contents = sent(&format!("DATA:text/plain; BASE64,{data}")).await;
        assert_eq!(contents.len(), 1);
        assert_eq!(contents[0]["data"], expected, "{data}");
    }
}

#[tokio::test]
async fn a_file_that_nobody_can_read_goes_as_text() {
    for uri in [
        "data:text/plain,secret%20text",
        "data:x;base64,s*cret",
        "secret",
    ] {
        let contents = sent(uri).await;
        assert_eq!(contents.len(), 1, "{uri}");
        assert!(contents[0]["data"].as_str().unwrap().contains(uri));
    }
}
