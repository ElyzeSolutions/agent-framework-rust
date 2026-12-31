//! A call at an MCP server says which question of the caller allowed it.

use std::collections::BTreeMap;

use agent_framework_core::types::Content;
use agent_framework_foundry_hosting_responses::HistorySource;
use serde_json::{Value, json};

use super::change;
use super::records::{MOST, RECORDS};
use crate::support::approvals::{after, asks, decide, decisions, question_with};
use crate::support::models::kept;
use crate::support::{Caller, Reply, agent, content, contents_of, host, input_of, stream, text};

fn question(letter: &str) -> Content {
    let arguments = json!("{\"path\": \"/foo\"}");
    question_with(
        &format!("native-{letter}"),
        &format!("call-{letter}"),
        &arguments,
    )
}

/// A call that a question allowed.
fn call(id: &str, question: Option<&str>) -> Content {
    let mut call = json!({
        "type": "mcp_server_tool_call", "call_id": id, "tool_name": "delete_file", "server_name": "my_server",
        "arguments": "{\"path\": \"/foo\"}",
    });
    if let Some(question) = question {
        call["additional_properties"] = json!({"approval_request_id": question});
    }
    content(call)
}

fn done(id: &str) -> Content {
    let output = json!([{"type": "text", "text": "ok"}]);
    content(json!({"type": "mcp_server_tool_result", "call_id": id, "output": output}))
}

/// The question of the caller on each call.
fn links(items: &[Value]) -> BTreeMap<String, Value> {
    let calls = items.iter().filter(|item| item["type"] == "mcp_call");
    let link = |call: &Value| {
        (
            call["id"].as_str().unwrap().to_owned(),
            call["approval_request_id"].clone(),
        )
    };
    calls.map(link).collect()
}

async fn stored(caller: &Caller, reply: &Reply) -> Value {
    caller
        .get(&format!("/responses/{}", reply.id()))
        .await
        .json()
}

#[tokio::test]
async fn test_mcp_call_carries_caller_facing_approval_request_id() {
    let questions = vec![question("a"), question("b")];
    let calls = [
        ("mcp-a", Some("native-a")),
        ("mcp-b", Some("native-b")),
        ("mcp-c", Some("native-unknown")),
        ("mcp-d", None),
    ];
    let contents = calls
        .iter()
        .flat_map(|(id, question)| [call(id, *question), done(id)]);
    let contents: Vec<Content> = contents.collect();
    for is_stream in [false, true] {
        let updates = questions.iter().map(|it| vec![it.clone()]).collect();
        let agent = agent(asks(questions.clone(), stream(updates))).then(after(contents.clone()));
        let caller = Caller::local(host(&agent));
        let first = caller.say("Hello", false).await;
        let ids = first.questions();
        let yes = ids.iter().map(|id| decide(id, true)).collect();
        let last = caller.reply_to(&first, yes, is_stream).await;
        let expected = BTreeMap::from([
            ("mcp-a".to_owned(), json!(ids[0])),
            ("mcp-b".to_owned(), json!(ids[1])),
            ("mcp-c".to_owned(), Value::Null),
            ("mcp-d".to_owned(), Value::Null),
        ]);
        assert_eq!(links(&last.output()), expected);
        let kept = stored(&caller, &last).await;
        assert_eq!(links(kept["output"].as_array().unwrap()), expected);
        if is_stream {
            for kind in ["response.output_item.added", "response.output_item.done"] {
                let items = last.events_of(kind).into_iter();
                let items: Vec<Value> = items.map(|event| event["item"].clone()).collect();
                assert_eq!(links(&items), expected, "{kind}");
            }
        }
    }
}

#[tokio::test]
async fn test_inbound_mcp_call_maps_issued_approval_request_id_to_native() {
    for is_stream in [false, true] {
        for (is_stored, is_truncated) in [(true, false), (true, true), (false, false)] {
            let asked = question("a");
            let ask = asks(vec![asked.clone()], stream(vec![vec![asked]]));
            let agent = agent(ask)
                .then(after(vec![call("mcp-a", Some("native-a"))]))
                .then(stream(vec![vec![text("done")]]));
            let (host, sessions) = kept(agent.clone(), HistorySource::Host);
            let caller = Caller::local(host);
            let first = caller.say("Hello", false).await;
            let yes = vec![decide(&first.question(), true)];
            let approved = caller.reply_to(&first, yes, false).await;
            approved.complete();
            assert!(!approved.body.contains("native-a"));
            assert!(
                !stored(&caller, &approved)
                    .await
                    .to_string()
                    .contains("native-a")
            );
            if is_truncated {
                let old = |index: usize| json!({"request_id": format!("old-{index}"), "approval_request_id": format!("mcpr_old_{index}")});
                change(&sessions, &approved.id(), |session| {
                    session.set(RECORDS, json!((0..MOST).map(old).collect::<Vec<_>>()));
                });
            }
            let more = json!({"previous_response_id": approved.id(), "store": is_stored});
            caller.say_with("next", is_stream, more).await.complete();
            let calls = contents_of(&input_of(&agent, 2), "mcp_server_tool_call");
            assert_eq!(calls.len(), 1);
            let link = &calls[0]["additional_properties"]["approval_request_id"];
            assert_eq!(link, "native-a");
        }
    }
}

#[tokio::test]
async fn test_denied_approval_is_not_linked_to_an_mcp_call() {
    for is_stream in [false, true] {
        let questions = vec![question("a"), question("b")];
        let updates = questions.iter().map(|it| vec![it.clone()]).collect();
        let contents = vec![call("mcp-a", Some("native-a")), done("mcp-a")];
        let agent = agent(asks(questions, stream(updates))).then(after(contents));
        let caller = Caller::local(host(&agent));
        let first = caller.say("Hello", false).await;
        let ids = first.questions();
        let both = vec![decide(&ids[0], true), decide(&ids[1], false)];
        let last = caller.reply_to(&first, both, is_stream).await;
        let expected = [
            ("native-a".to_owned(), true),
            ("native-b".to_owned(), false),
        ];
        assert_eq!(decisions(&input_of(&agent, 1)), expected);
        let expected = BTreeMap::from([("mcp-a".to_owned(), json!(ids[0]))]);
        assert_eq!(links(&last.output()), expected);
        let kept = stored(&caller, &last).await;
        assert!(!kept["output"].to_string().contains(&ids[1]));
    }
}
