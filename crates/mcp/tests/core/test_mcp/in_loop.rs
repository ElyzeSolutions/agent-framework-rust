//! Tools of a server in a run with a model.

use agent_framework_core::Tool;
use agent_framework_core::types::{Content, Message};
use agent_framework_mcp::{ApprovalLists, HOST_PAYLOAD};
use agent_framework_testkit::{FakeClient, Play, Played, answer, contents, options, say};
use serde_json::{Value, json};

use super::tools;
use crate::support::fake::{FakeServer, tool};

/// A model that calls these tools one time and then answers.
fn calls(names: &[&str]) -> FakeClient {
    let call = |name: &&str| Content::function_call(format!("call-{name}"), *name, "{}");
    FakeClient::new([answer(names.iter().map(call).collect()), say("done")])
}

async fn play(client: &FakeClient, tools: &[Tool], is_streamed: bool) -> Played {
    Play::new(client, options(tools)).run(is_streamed).await
}

fn results<'a>(messages: impl IntoIterator<Item = &'a Message>) -> Vec<&'a Content> {
    let parts = contents(messages).into_iter();
    parts
        .filter(|part| part.as_function_result().is_some())
        .collect()
}

#[tokio::test]
async fn test_mcp_tool_named_in_neither_list_waits_for_approval_with_default() {
    for is_streamed in [false, true] {
        let fake = FakeServer::new().with_tools(["search_docs", "delete_records"].map(tool));
        let lists = ApprovalLists::new().never(["search_docs"]);
        let approval = lists.default_needs_approval(true);
        let server = fake.builder().approval(approval).build().unwrap();
        let tools = tools(&server).await;

        for (name, asks) in [("search_docs", false), ("delete_records", true)] {
            let played = play(&calls(&[name]), &tools, is_streamed).await;
            let parts = contents(&played.response().messages);
            let asked: Vec<_> = parts
                .iter()
                .filter_map(|part| part.as_approval_request()?.function_call.as_function_call())
                .map(|call| call.name.as_str())
                .collect();
            assert_eq!(!asked.is_empty(), asks, "{name}: {asked:?}");
            assert!(asked.iter().all(|asked| *asked == name));
            // Only the first tool ran.
            assert_eq!(fake.count("tools/call"), 1);
        }
    }
}

#[tokio::test]
async fn test_mcp_host_payload_survives_real_function_loop() {
    for is_streamed in [false, true] {
        let fake = FakeServer::new().with_tools([tool("widget")]);
        let fake = fake.on("tools/call", |_| {
            Ok(json!({
                "content": [{"type": "text", "text": "model projection"}],
                "structuredContent": {"widget": "complete"},
                "_meta": {"source": "server"},
            }))
        });
        let client = calls(&["widget"]);
        let played = play(&client, &tools(&fake.server()).await, is_streamed).await;

        let requests = client.requests();
        assert_eq!(requests.len(), 2);
        let sent = results(requests[1].messages.visible());
        let kept = results(&played.response().messages);
        assert_eq!((sent.len(), kept.len()), (1, 1));
        let complete = json!({"widget": "complete"});
        for result in [sent[0], kept[0]] {
            let payload = &result.additional_properties[HOST_PAYLOAD];
            assert_eq!(payload["structuredContent"], complete);
            let items = result.as_function_result().unwrap().items.as_deref();
            let items = items.unwrap();
            assert!(!items.is_empty());
            let is_marked = |item: &Content| item.additional_properties.contains_key(HOST_PAYLOAD);
            assert!(!items.iter().any(is_marked));
            let json = serde_json::to_value(result).unwrap();
            let restored: Content = serde_json::from_value(json).unwrap();
            let payload = &restored.additional_properties[HOST_PAYLOAD];
            assert_eq!(payload["structuredContent"], complete);
        }
        let streamed = played.contents();
        let streamed = streamed.filter(|part| part.as_function_result().is_some());
        let marks: Vec<_> = streamed
            .map(|part| part.additional_properties.contains_key(HOST_PAYLOAD))
            .collect();
        assert_eq!(marks, if is_streamed { vec![true] } else { vec![] });
    }
}

/// The properties of the results of a run with the tools `one` and `two`, each with a large result.
async fn two_large_results(limit: Option<usize>) -> Vec<Value> {
    let fake = FakeServer::new().with_tools(["one", "two"].map(tool));
    let fake = fake.on("tools/call", |request| {
        let name = request["name"].as_str().unwrap();
        Ok(json!({
            "content": [{"type": "text", "text": name}],
            "structuredContent": {"data": name.repeat(120)},
            "_meta": {"source": name.repeat(12)},
        }))
    });
    let builder = fake.builder().max_host_payload_bytes(limit);
    let tools = tools(&builder.build().unwrap()).await;
    let played = play(&calls(&["one", "two"]), &tools, false).await;
    let results = results(&played.response().messages).into_iter();
    results
        .map(|result| Value::Object(result.additional_properties.clone()))
        .collect()
}

#[tokio::test]
async fn test_mcp_host_payload_has_aggregate_request_budget() {
    for (limit, expected) in [(Some(768), 1), (None, 2)] {
        let kept = two_large_results(limit).await;
        assert_eq!(kept.len(), 2);
        let values = |key: &str| {
            kept.iter()
                .filter_map(|one| one.get(key))
                .collect::<Vec<_>>()
        };
        let payloads = values(HOST_PAYLOAD);
        assert_eq!(payloads.len(), expected);
        let all = payloads.into_iter().chain(values("_meta"));
        let size: usize = all.map(|value| value.to_string().len()).sum();
        assert!(limit.is_none_or(|limit| size <= limit), "{size}");
    }
}
