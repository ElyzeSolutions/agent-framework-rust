//! A tool needs something from a person. The request goes to the caller, and the model gets no answer yet.

use std::num::NonZero;
use std::sync::Arc;

use agent_framework_core::types::{Content, ContentKind, JsonMap};
use agent_framework_core::{Session, Tool, ToolError};
use agent_framework_testkit::{
    FakeClient, Play, answer, contents, kinds, options, results, say, tool,
};
use serde_json::json;
use tokio::sync::Notify;

use super::{empty_call, with_conversation};

const LINK: &str = "https://consent.example.com/authorize";

/// A tool with a text argument `task` that needs these parts from a person.
fn needs(name: &str, parts: &[Content]) -> Tool {
    let schema = json!({"type": "object", "properties": {"task": {"type": "string"}}});
    let parts = parts.to_vec();
    Tool::with_schema(name, "", schema, move |_: JsonMap, _| {
        let parts = parts.clone();
        async move { Err::<String, _>(ToolError::NeedsInput(parts)) }
    })
}

/// The model calls this tool one time. The result has all parts of the answer.
async fn call_once(tool: &Tool) -> Vec<Content> {
    let call = Content::function_call("1", tool.name(), r#"{"task": "do it"}"#);
    let client = FakeClient::new([answer(vec![call]), say("handled")]);
    let play = Play::new(&client, options(std::slice::from_ref(tool)));
    let play = play.config(|config| config.limits.tool_calls = NonZero::new(1));
    let response = play.whole().await.unwrap().response;
    contents(&response.messages).into_iter().cloned().collect()
}

/// The addresses of all requests for a consent.
fn links<'a>(contents: impl IntoIterator<Item = &'a Content>) -> Vec<&'a str> {
    let contents = contents.into_iter();
    contents
        .filter(|content| content.user_input_request)
        .filter_map(|content| match &content.kind {
            ContentKind::ConsentRequest(request) => Some(request.consent_link.as_str()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn test_oauth_consent_preserves_already_dispatched_sibling() {
    for is_streamed in [false, true] {
        let (started, finish) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        let schema = json!({"type": "object"});
        let (start, end) = (Arc::clone(&started), Arc::clone(&finish));
        let inflight =
            Tool::with_schema("inflight_tool", "", schema.clone(), move |_: JsonMap, _| {
                let (start, end) = (Arc::clone(&start), Arc::clone(&end));
                async move {
                    start.notify_one();
                    end.notified().await;
                    "settled sibling"
                }
            });
        let consent = Tool::with_schema("consent_tool", "", schema, move |_: JsonMap, _| {
            let (started, finish) = (Arc::clone(&started), Arc::clone(&finish));
            async move {
                started.notified().await;
                finish.notify_one();
                Err::<String, _>(ToolError::NeedsInput(vec![Content::consent_request(LINK)]))
            }
        });
        let client = FakeClient::new([answer(vec![
            empty_call("inflight", "inflight_tool"),
            empty_call("consent", "consent_tool"),
        ])]);
        let play = Play::new(&client, options(&[inflight, consent]));
        let played = play.run(is_streamed).await;
        let results = results(&played.response().messages);
        assert_eq!(results.len(), 2);
        assert_eq!(results[0], ("inflight", "settled sibling"));
        assert_eq!(results[1].0, "consent");
    }
}

#[tokio::test]
async fn test_provider_oauth_consent_is_not_locally_settled() {
    for is_streamed in [false, true] {
        let unused = tool("unused_tool", &[], |_| "never".to_owned());
        let link = Content::consent_request("https://consent.example.com/provider");
        let reply = with_conversation(answer(vec![link]), "resp_provider_consent");
        let client = FakeClient::new([reply]);
        let session = Session::new();
        let play = Play::new(&client, options(std::slice::from_ref(&unused)));
        let played = play.session(&session).run(is_streamed).await;
        assert_eq!((client.calls(), unused.call_count()), (1, 0));
        assert_eq!(session.service_id(), Some(json!("resp_provider_consent")));
        assert_eq!(
            kinds(&played.response().messages),
            ["oauth_consent_request"]
        );
    }
}

#[tokio::test]
async fn test_oauth_consent_supplied_terminal_result_stays_single_and_immutable() {
    let mut supplied = Content::function_result("unbound", "custom consent result");
    supplied.as_function_result_mut().unwrap().id = Some("caller-result".to_owned());
    let parts = [supplied, Content::consent_request(LINK)];
    let original = json!(parts);
    let mut call = empty_call("bound", "request_consent");
    call.as_function_call_mut().unwrap().id = Some("occurrence".to_owned());
    let client = FakeClient::new([answer(vec![call])]);
    let play = Play::new(&client, options(&[needs("request_consent", &parts)]));
    let response = play.whole().await.unwrap().response;
    let contents = contents(&response.messages).into_iter();
    let results: Vec<_> = contents.filter_map(Content::as_function_result).collect();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].call_id, "bound");
    assert_eq!(results[0].id.as_deref(), Some("occurrence"));
    assert_eq!(results[0].text(), "custom consent result");
    assert_eq!(json!(parts), original);
}

#[tokio::test]
async fn test_user_input_request_propagates_through_as_tool() {
    let link = "https://login.microsoftonline.com/consent";
    let tool = needs("delegate_agent", &[Content::consent_request(link)]);
    assert_eq!(links(&call_once(&tool).await), [link]);
}

/// The Python test also reads the counter of tool calls. Here the counter stays inside the run.
#[tokio::test]
async fn test_user_input_request_multiple_contents_propagate() {
    let addresses = [1, 2, 3].map(|number| format!("https://example.com/consent{number}"));
    let parts = addresses.clone().map(Content::consent_request);
    let tool = needs("multi_request_tool", &parts);
    assert_eq!(links(&call_once(&tool).await), addresses);
    assert_eq!(tool.call_count(), 1);
}

#[tokio::test]
async fn test_user_input_request_empty_contents_returns_fallback() {
    let contents = call_once(&needs("empty_request_tool", &[])).await;
    let results: Vec<_> = contents
        .iter()
        .filter_map(Content::as_function_result)
        .collect();
    assert_eq!(results.len(), 1);
    assert!(results[0].text().contains("user input"));
}
