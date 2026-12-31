//! Each call has an id of the framework, and the caller sees the same id everywhere.

use agent_framework_core::types::{ChatResponse, Content, FunctionCall, JsonMap, Message, Role};
use agent_framework_testkit::{FakeClient, Play, answer, options, results, say, tool, update};
use serde_json::json;

use super::{empty_call, function_calls};

fn with_id(mut content: Content, id: &str) -> Content {
    content.as_function_call_mut().unwrap().id = Some(id.to_owned());
    content
}

fn ids(call: &FunctionCall) -> (String, String) {
    (call.id.clone().unwrap(), call.call_id.clone())
}

#[tokio::test]
async fn test_actionable_function_call_gets_stable_occurrence_identity() {
    let write = tool("guarded_write", &[], |_| "done".to_owned()).needs_approval();
    let client = FakeClient::new([answer(vec![empty_call("provider-call", "guarded_write")])]);
    let answer = Play::new(&client, options(&[write])).whole().await.unwrap();
    let messages = &answer.response.messages;
    let calls = function_calls(messages);
    assert_eq!(calls.len(), 1);
    let (id, call_id) = ids(calls[0]);
    assert_ne!(id, "");
    assert_eq!(call_id, "provider-call");
    let request = messages[0].contents[1].as_approval_request().unwrap();
    let asked = request.function_call.as_function_call().unwrap();
    assert_eq!(asked.id.as_ref(), Some(&id), "the id does not change");
}

#[tokio::test]
async fn test_extract_function_calls_preserves_distinct_occurrences_with_reused_call_id() {
    let first = tool("first", &[], |_| "one".to_owned());
    let second = tool("second", &[], |_| "two".to_owned());
    let client = FakeClient::new([answer(vec![
        with_id(empty_call("provider-reused", "first"), "occurrence-1"),
        with_id(empty_call("provider-reused", "second"), "occurrence-2"),
    ])])
    .then(say("done"));
    let play = Play::new(&client, options(&[first.clone(), second.clone()]));
    let answer = play.whole().await.unwrap();
    assert_eq!((first.call_count(), second.call_count()), (1, 1));
    let result_ids: Vec<_> = answer.response.messages[1]
        .contents
        .iter()
        .map(|content| content.as_function_result().unwrap().id.clone().unwrap())
        .collect();
    assert_eq!(result_ids, ["occurrence-1", "occurrence-2"]);
}

#[tokio::test]
async fn test_extract_function_calls_keeps_later_occurrence_after_reused_call_id_result() {
    let first = tool("first", &[], |_| "one".to_owned());
    let second = tool("second", &[], |_| "two".to_owned());
    let response = ChatResponse::new(vec![
        Message::new(
            Role::ASSISTANT,
            vec![with_id(
                empty_call("provider-reused", "first"),
                "occurrence-1",
            )],
        ),
        Message::tool(vec![Content::function_result("provider-reused", "done")]),
        Message::new(
            Role::ASSISTANT,
            vec![with_id(
                empty_call("provider-reused", "second"),
                "occurrence-2",
            )],
        ),
    ]);
    let client = FakeClient::new([response, say("done")]);
    let play = Play::new(&client, options(&[first.clone(), second.clone()]));
    let answer = play.whole().await.unwrap();
    assert_eq!((first.call_count(), second.call_count()), (0, 1));
    assert_eq!(
        results(&answer.response.messages),
        [("provider-reused", "done"), ("provider-reused", "two")]
    );
}

#[tokio::test]
async fn test_actionable_function_call_uses_occurrence_identity_for_empty_call_id() {
    let write = tool("guarded_write", &[], |_| "done".to_owned()).needs_approval();
    let client = FakeClient::new([answer(vec![empty_call("", "guarded_write")])]);
    let answer = Play::new(&client, options(&[write])).whole().await.unwrap();
    let calls = function_calls(&answer.response.messages);
    assert_eq!(calls.len(), 1);
    let (id, call_id) = ids(calls[0]);
    assert_ne!(id, "");
    assert_eq!(call_id, id);
}

#[tokio::test]
async fn test_streaming_empty_call_id_keeps_occurrence_identity_through_approval() {
    let write = tool("guarded_write", &[], |_| "done".to_owned()).needs_approval();
    let client = FakeClient::new([vec![update(vec![empty_call("", "guarded_write")])]]);
    let played = Play::new(&client, options(&[write])).stream().await;
    let calls: Vec<_> = played
        .contents()
        .filter_map(Content::as_function_call)
        .collect();
    assert_eq!(calls.len(), 1);
    let (id, call_id) = ids(calls[0]);
    assert_ne!(id, "");
    assert_eq!(call_id, id);
    let requests: Vec<_> = played
        .contents()
        .filter_map(Content::as_approval_request)
        .collect();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].id, id);
    let asked = requests[0].function_call.as_function_call().unwrap();
    assert_eq!(ids(asked), (id.clone(), id));
}

#[tokio::test]
async fn test_streaming_empty_call_id_delta_reuses_opening_call_identity() {
    let write = tool("guarded_write", &["value"], |_| "done".to_owned()).needs_approval();
    let index = |content: Content| content.with_property("tool_call_index", 0);
    let opening = Content::function_call("provider-call", "guarded_write", r#"{"value":"#);
    let rest = Content::function_call("", "", r#""done"}"#);
    let client = FakeClient::new([vec![
        update(vec![index(opening)]),
        update(vec![index(rest)]),
    ]]);
    let played = Play::new(&client, options(&[write])).stream().await;
    let calls: Vec<_> = played
        .contents()
        .filter_map(Content::as_function_call)
        .map(ids)
        .collect();
    assert_eq!(calls.len(), 2);
    assert_ne!(calls[0].0, "");
    assert_eq!(calls[0], calls[1]);
    assert_eq!(calls[0].1, "provider-call");
    let requests: Vec<_> = played
        .contents()
        .filter_map(Content::as_approval_request)
        .collect();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].id, calls[0].0);
    let asked = requests[0].function_call.as_function_call().unwrap();
    assert_eq!(asked.call_id, "provider-call");
}

#[tokio::test]
async fn test_streaming_named_calls_with_reused_call_id_get_distinct_occurrences() {
    let first = tool("first_write", &[], |_| "first".to_owned()).needs_approval();
    let second = tool("second_write", &[], |_| "second".to_owned()).needs_approval();
    let client = FakeClient::new([vec![
        update(vec![empty_call("provider-reused", "first_write")]),
        update(vec![empty_call("provider-reused", "second_write")]),
    ]]);
    let played = Play::new(&client, options(&[first, second])).stream().await;
    let streamed: Vec<_> = played
        .contents()
        .filter_map(Content::as_function_call)
        .collect();
    let names: Vec<_> = streamed.iter().map(|call| call.name.as_str()).collect();
    assert_eq!(names, ["first_write", "second_write"]);
    assert!(
        streamed
            .iter()
            .all(|call| call.call_id == "provider-reused")
    );
    assert_ne!(ids(streamed[0]).0, ids(streamed[1]).0);
    let end = function_calls(&played.response().messages);
    let end: Vec<_> = end.iter().map(|call| (&call.id, &call.name)).collect();
    let streamed: Vec<_> = streamed.iter().map(|call| (&call.id, &call.name)).collect();
    assert_eq!(end, streamed);
}

#[tokio::test]
async fn test_streaming_interleaved_indexed_call_fragments_coalesce_by_occurrence() {
    let first = tool("first_write", &["value"], |_| String::new()).needs_approval();
    let second = tool("second_write", &["value"], |_| String::new()).needs_approval();
    let fragment = |call_id: &str, name: &str, arguments: &str, id: &str| {
        let content = Content::function_call(call_id, name, arguments);
        update(vec![with_id(content, id)])
    };
    let client = FakeClient::new([vec![
        fragment("provider-a", "first_write", r#"{"value":"#, "occurrence-0"),
        fragment("provider-b", "second_write", r#"{"value":"#, "occurrence-1"),
        fragment("provider-a", "", r#""first"}"#, "occurrence-0"),
        fragment("provider-b", "", r#""second"}"#, "occurrence-1"),
    ]]);
    let played = Play::new(&client, options(&[first, second])).stream().await;
    let value = |text: &str| json!({"value": text}).as_object().unwrap().clone();
    let end = function_calls(&played.response().messages);
    let facts = |call: &FunctionCall| -> (String, String, JsonMap) {
        let (id, call_id) = ids(call);
        (id, call_id, call.arguments_map())
    };
    let expected = [
        (
            "occurrence-0".to_owned(),
            "provider-a".to_owned(),
            value("first"),
        ),
        (
            "occurrence-1".to_owned(),
            "provider-b".to_owned(),
            value("second"),
        ),
    ];
    assert_eq!(end.into_iter().map(facts).collect::<Vec<_>>(), expected);
    let requests: Vec<_> = played
        .contents()
        .filter_map(Content::as_approval_request)
        .collect();
    let asked = requests
        .iter()
        .map(|request| request.function_call.as_function_call().unwrap());
    assert_eq!(asked.map(facts).collect::<Vec<_>>(), expected);
    let streamed = played
        .contents()
        .filter_map(Content::as_function_call)
        .map(ids);
    let pair = |place: usize| (expected[place].0.clone(), expected[place].1.clone());
    assert_eq!(
        streamed.collect::<Vec<_>>(),
        [pair(0), pair(1), pair(0), pair(1)]
    );
}
