//! After a limit nobody runs a tool. So the last answer has no call and no local request, but it keeps what the provider did itself.

use std::num::NonZeroU32;

use agent_framework_core::Tool;
use agent_framework_core::types::{Content, FinishReason, JsonMap};
use agent_framework_testkit::{FakeClient, Play, Played, answer, contents, options, update};
use serde_json::json;

use super::{FALLBACK, function_calls, key_call, lookup};

const LIMITS: [&str; 2] = ["max_function_calls", "max_iterations"];

fn play(client: &FakeClient, tool: &Tool, limit: &str) -> Play {
    let play = Play::new(client, options(std::slice::from_ref(tool)));
    play.config(|config| {
        if limit == "max_iterations" {
            config.limits.model_calls = 1;
        } else {
            config.limits.model_calls = 10;
            config.limits.tool_calls = NonZeroU32::new(1);
        }
    })
}

/// A call or a request that comes after the limit.
fn local(kind: &str) -> Content {
    let call = key_call("local_call_2", "b");
    match kind {
        "function_call" => call,
        _ => Content::approval_request("local_approval_2", call),
    }
}

/// The provider ran a tool of its own and tells about it.
fn transcript() -> Vec<Content> {
    let mut call = Content::function_call("provider_call_2", "provider_lookup", r#"{"key": "b"}"#);
    call.as_function_call_mut().unwrap().informational_only = true;
    vec![
        call,
        Content::function_result("provider_call_2", "Value for b"),
        Content::text("Provider completed the lookup."),
    ]
}

fn hosted_request() -> Content {
    let call = Content::function_call("hosted_call_2", "hosted_lookup", r#"{"key": "b"}"#);
    let call = call.with_property("server_label", "hosted-server");
    Content::approval_request("hosted_approval_2", call)
}

/// One call, and then a last answer with these parts.
async fn whole(limit: &str, last: Vec<Content>) -> agent_framework_core::types::ChatResponse {
    let tool = lookup();
    let client = FakeClient::new([answer(vec![key_call("call_1", "a")])]).with_final(answer(last));
    let answer = play(&client, &tool, limit).whole().await.unwrap();
    assert_eq!(tool.call_count(), 1);
    answer.response
}

async fn stream(limit: &str, last: agent_framework_core::types::ChatResponseUpdate) -> Played {
    let tool = lookup();
    let client =
        FakeClient::new([vec![update(vec![key_call("call_1", "a")])]]).with_final(vec![last]);
    let played = play(&client, &tool, limit).stream().await;
    assert_eq!(tool.call_count(), 1);
    assert!(played.end.is_ok());
    played
}

fn request_ids<'a>(contents: impl IntoIterator<Item = &'a Content>) -> Vec<&'a str> {
    let requests = contents
        .into_iter()
        .filter_map(Content::as_approval_request);
    requests.map(|request| request.id.as_str()).collect()
}

fn texts(played: &Played) -> Vec<&str> {
    played.contents().filter_map(Content::as_text).collect()
}

#[tokio::test]
async fn test_function_invocation_limit_drops_unexecutable_tool_content() {
    for limit in LIMITS {
        for kind in ["function_call", "function_approval_request"] {
            let response = whole(limit, vec![local(kind)]).await;
            let calls = function_calls(&response.messages);
            assert_eq!(calls.len(), 1, "{limit} {kind}");
            assert_eq!(calls[0].call_id, "call_1");
            assert_eq!(request_ids(contents(&response.messages)), [""; 0]);
            assert_eq!(response.messages.last().unwrap().text(), FALLBACK);
        }
    }
}

#[tokio::test]
async fn test_streaming_function_invocation_limit_drops_unexecutable_tool_content() {
    for limit in LIMITS {
        for kind in ["function_call", "function_approval_request"] {
            let played = stream(limit, update(vec![local(kind)])).await;
            assert_eq!(
                played.kinds(),
                ["function_call", "function_result", "text"],
                "{limit} {kind}"
            );
            assert_eq!(played.updates.last().unwrap().text(), FALLBACK);
        }
    }
}

#[tokio::test]
async fn test_streaming_function_invocation_limit_preserves_metadata_after_tool_content_is_dropped()
{
    for limit in LIMITS {
        for kind in ["function_call", "function_approval_request"] {
            let facts = JsonMap::from_iter([("provider_metadata".to_owned(), json!("keep"))]);
            let mut last = update(vec![local(kind)]);
            last.additional_properties = Some(facts.clone());
            last.finish_reason = Some(FinishReason::STOP);
            let played = stream(limit, last).await;
            let updates = played.updates.iter();
            let kept: Vec<_> = updates
                .filter(|update| update.additional_properties.as_ref() == Some(&facts))
                .collect();
            assert_eq!(kept.len(), 1, "{limit} {kind}");
            assert_eq!(kept[0].finish_reason, Some(FinishReason::STOP));
            assert_eq!(kept[0].contents, []);
        }
    }
}

#[tokio::test]
async fn test_function_invocation_limit_preserves_provider_executed_tool_pair() {
    for limit in LIMITS {
        let mut last = vec![local("function_call")];
        last.extend(transcript());
        let response = whole(limit, last).await;
        let last = response.messages.last().unwrap();
        assert_eq!(last.contents, transcript(), "{limit}");
        assert_eq!(last.text(), "Provider completed the lookup.");
    }
}

/// The kinds of the parts with this call id. No part has the id of the call that came after the limit.
fn provider_parts(played: &Played) -> Vec<&str> {
    let call_id = |content: &Content| {
        let call = content.as_function_call().map(|call| call.call_id.clone());
        call.or_else(|| {
            content
                .as_function_result()
                .map(|result| result.call_id.clone())
        })
    };
    assert!(
        played
            .contents()
            .all(|content| call_id(content).as_deref() != Some("local_call_2"))
    );
    let parts = played
        .contents()
        .filter(|part| call_id(part).as_deref() == Some("provider_call_2"));
    parts.map(Content::type_name).collect()
}

#[tokio::test]
async fn test_streaming_function_invocation_limit_preserves_provider_executed_tool_pair() {
    for limit in LIMITS {
        let mut last = vec![local("function_call")];
        last.extend(transcript());
        let played = stream(limit, update(last)).await;
        assert_eq!(
            provider_parts(&played),
            ["function_call", "function_result"],
            "{limit}"
        );
        assert_eq!(texts(&played), ["Provider completed the lookup."]);
    }
}

#[tokio::test]
async fn test_function_invocation_limit_appends_fallback_after_provider_executed_tool_pair() {
    let pair = transcript()[..2].to_vec();
    let mut last = vec![local("function_call")];
    last.extend(pair.clone());
    let response = whole("max_function_calls", last).await;
    let [.., before, last] = response.messages.as_slice() else {
        panic!("two messages are missing");
    };
    assert_eq!(before.contents, pair);
    assert_eq!(last.text(), FALLBACK);
}

#[tokio::test]
async fn test_streaming_function_invocation_limit_appends_fallback_after_provider_executed_tool_pair()
 {
    let mut last = vec![local("function_call")];
    last.extend(transcript()[..2].to_vec());
    let played = stream("max_function_calls", update(last)).await;
    assert_eq!(
        provider_parts(&played),
        ["function_call", "function_result"]
    );
    assert_eq!(played.updates.last().unwrap().text(), FALLBACK);
}

#[tokio::test]
async fn test_function_invocation_limit_preserves_hosted_approval_request() {
    for limit in LIMITS {
        let last = vec![local("function_approval_request"), hosted_request()];
        let response = whole(limit, last).await;
        assert_eq!(
            request_ids(contents(&response.messages)),
            ["hosted_approval_2"],
            "{limit}"
        );
        assert_eq!(
            response.text(),
            "",
            "a request is an answer, so there is no fixed text"
        );
    }
}

#[tokio::test]
async fn test_streaming_function_invocation_limit_preserves_hosted_approval_request() {
    for limit in LIMITS {
        let last = vec![local("function_approval_request"), hosted_request()];
        let played = stream(limit, update(last)).await;
        assert_eq!(
            request_ids(played.contents()),
            ["hosted_approval_2"],
            "{limit}"
        );
        assert_eq!(texts(&played), [""; 0]);
    }
}
