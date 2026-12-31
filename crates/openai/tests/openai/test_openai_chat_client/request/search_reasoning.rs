//! Searches that follow from reasoning.

use agent_framework_core::types::{ErrorKind, Message};
use agent_framework_core::{ChatOptions, ChatRequest, Delivery};
use serde_json::{Value, json};

use super::reasoning::{encrypted, plain};
use super::search::{TOOLS, action, call, result};
use crate::requests::{Service, assistant, client_of, send, stateless, types};

#[test]
fn test_stateless_search_reasoning_validation_distinguishes_tools_with_the_same_call_id() {
    let input = stateless(&[
        assistant(vec![
            plain("rs_missing", "reasoning"),
            call("web_search", json!({})),
        ]),
        Message::user("Search these files instead."),
        assistant(vec![result(
            "file_search",
            json!({"queries": [], "results": []}),
        )]),
    ]);
    assert_eq!(types(&input), ["message", "file_search_call"]);
}

#[test]
fn test_stateless_reasoning_group_with_native_search_requires_replayable_reasoning() {
    for tool in TOOLS {
        let is_file = tool == "file_search";
        let (asked, answer) = if is_file {
            let answer = json!({"queries": ["kestrel"], "results": []});
            (json!({"queries": ["kestrel"]}), answer)
        } else {
            (action(), json!({"action": action()}))
        };
        for content in [call(tool, asked), result(tool, answer)] {
            for delivery in [Delivery::Whole, Delivery::Streamed] {
                let thought = plain("rs_missing", "reasoning");
                let messages = vec![assistant(vec![thought, content.clone()])];
                let options = ChatOptions {
                    store: Some(false),
                    ..ChatOptions::default()
                };
                let service = Service::new();
                let request = ChatRequest::new(messages, options).with_delivery(delivery);
                let error = send(&client_of(&service), request).unwrap_err();
                assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
                let (_, rest) = error.message().split_once("rs_missing").unwrap();
                assert!(rest.contains("search_1"), "{error}");
                assert!(service.requests().is_empty());
            }
        }
    }
}

#[test]
fn test_stateless_native_search_replays_with_its_protected_reasoning() {
    let queries = json!({"queries": ["kestrel"]});
    for (tool, asked, answer, is_text) in [
        ("file_search", &queries, json!({}), true),
        ("file_search", &queries, json!({"results": null}), true),
        ("file_search", &queries, json!({"results": []}), false),
        ("web_search", &action(), json!({"action": action()}), false),
    ] {
        let messages = [
            assistant(vec![encrypted("rs_1", "reasoning")]),
            assistant(vec![
                call(tool, asked.clone()),
                result(tool, answer.clone()),
            ]),
        ];
        let saved = serde_json::to_value(&messages).unwrap();
        let restored: Vec<Message> = serde_json::from_value(saved.clone()).unwrap();
        let input = stateless(&restored);
        assert_eq!(input[0]["type"], "reasoning");
        assert_eq!(input[0]["encrypted_content"], "encrypted-reasoning");
        assert_eq!(input.len(), 2);
        if is_text {
            assert_eq!(input[1]["type"], "message");
            assert_eq!(input[1]["role"], "assistant");
            let text = input[1]["content"].as_str().unwrap();
            let mut expected = json!({
                "type": "file_search_call",
                "id": "search_1",
                "status": "completed",
                "queries": ["kestrel"],
            });
            if let Some(results) = answer.get("results") {
                expected["results"] = results.clone();
            }
            assert_eq!(serde_json::from_str::<Value>(text).unwrap(), expected);
        } else {
            assert_eq!(input[1]["type"], format!("{tool}_call"));
        }
        assert_eq!(serde_json::to_value(&restored).unwrap(), saved);
    }
}
