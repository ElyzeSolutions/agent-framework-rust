use agent_framework_testkit::ScriptedAgent;
use serde_json::{Value, json};

use crate::server::{hosting, id, with_conversations};

#[tokio::test]
async fn validate_request_async_nonexistent_conversation_returns_not_found_error_async() {
    let agent = ScriptedAgent::saying("Ok");
    let site = with_conversations(agent.clone());
    let body = json!({"input": "Hi", "conversation": "conv_nothing"});
    site.post("/responses", &body).await.error(404);
    assert!(agent.requests().is_empty());
}

#[tokio::test]
async fn validate_request_async_existing_conversation_returns_null_async() {
    let site = with_conversations(ScriptedAgent::saying("Ok"));
    let conversation = site.new_conversation().await;
    let answer = site
        .respond(json!({"input": "Hi", "conversation": conversation}))
        .await;
    assert_eq!(answer["status"], "completed");
}

#[tokio::test]
async fn validate_request_async_conversation_supplied_but_no_storage_returns_null_async() {
    let site = hosting(ScriptedAgent::saying("Ok"));
    let answer = site
        .respond(json!({"input": "Hi", "conversation": "conv_any"}))
        .await;
    assert_eq!(answer["conversation"]["id"], "conv_any");
}

/// The order, the positions of `after` and `before`, the limit, the positions of the page, and whether there is more.
type Case = (
    &'static str,
    Option<usize>,
    Option<usize>,
    Option<u32>,
    &'static [usize],
    bool,
);

#[tokio::test]
async fn list_response_input_items_async_returns_the_items_the_cursors_select_async() {
    let site = hosting(ScriptedAgent::saying("Ok"));
    let input: Vec<_> = (0..6)
        .map(|at| json!({"role": "user", "content": format!("message {at}")}))
        .collect();
    let path = format!(
        "/responses/{}/input_items",
        id(&site.respond(json!({"input": input})).await)
    );
    let all = site.get(&format!("{path}?order=asc")).await.json();
    let ids: Vec<_> = all["data"].as_array().unwrap().iter().map(id).collect();
    let name = |at: Option<usize>| {
        let at = at?;
        Some(
            ids.get(at)
                .cloned()
                .unwrap_or_else(|| "msg_unknown".to_owned()),
        )
    };

    let cases: [Case; 10] = [
        ("asc", None, None, None, &[0, 1, 2, 3, 4, 5], false),
        ("asc", Some(1), None, None, &[2, 3, 4, 5], false),
        ("asc", None, Some(4), None, &[0, 1, 2, 3], false),
        ("asc", Some(1), Some(4), None, &[2, 3], false),
        // In the order of the page, 4 comes before 1.
        ("desc", Some(4), Some(1), None, &[3, 2], false),
        ("asc", Some(1), Some(4), Some(1), &[2], true),
        ("asc", Some(4), Some(1), None, &[], false),
        ("asc", Some(2), Some(2), None, &[], false),
        ("asc", Some(99), None, None, &[0, 1, 2, 3, 4, 5], false),
        ("asc", None, Some(99), None, &[0, 1, 2, 3, 4, 5], false),
    ];
    for (order, after, before, limit, expected, has_more) in cases {
        let mut address = format!("{path}?order={order}");
        for (field, value) in [
            ("after", name(after)),
            ("before", name(before)),
            ("limit", limit.map(|limit| limit.to_string())),
        ] {
            if let Some(value) = value {
                address.extend(["&", field, "=", &value]);
            }
        }
        let page: Value = site.get(&address).await.json();
        let found: Vec<_> = page["data"].as_array().unwrap().iter().map(id).collect();
        let expected: Vec<_> = expected.iter().map(|at| ids[*at].clone()).collect();
        assert_eq!(found, expected, "{address}");
        assert_eq!(page["has_more"], has_more, "{address}");
    }
}
