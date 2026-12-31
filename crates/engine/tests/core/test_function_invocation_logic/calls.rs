//! Only calls that are work for the loop run.

use agent_framework_core::types::Content;
use agent_framework_testkit::{FakeClient, Play, answer, options, tool, update};

use super::{call, processed};

fn informational(call_id: &str, name: &str) -> Content {
    let mut content = call(call_id, name, "value1");
    content.as_function_call_mut().unwrap().informational_only = true;
    content
}

/// The model gives these parts. They come back as they are, and the tool does not run.
async fn comes_back(contents: Vec<Content>, name: &str, needs_approval: bool) {
    let mut tool = tool(name, &["arg1"], processed);
    if needs_approval {
        tool = tool.needs_approval();
    }
    let client = FakeClient::new([answer(contents.clone())]);
    let play = Play::new(&client, options(std::slice::from_ref(&tool)));
    let answer = play.whole().await.unwrap();
    assert_eq!(tool.call_count(), 0);
    assert_eq!(answer.response.messages.len(), 1);
    assert_eq!(answer.response.messages[0].contents, contents);
}

#[tokio::test]
async fn test_informational_only_function_call_is_not_invoked() {
    let call = informational("1", "no_approval_func");
    comes_back(vec![call], "no_approval_func", false).await;
}

#[tokio::test]
async fn test_hosted_function_call_is_not_invoked() {
    let mut hosted = call("1", "provider_tool", "value1");
    hosted.as_function_call_mut().unwrap().hosted = true;
    comes_back(vec![hosted], "provider_tool", false).await;
}

#[tokio::test]
async fn test_only_actionable_function_calls_are_invoked() {
    let call = informational("1", "no_approval_func");
    let text = Content::text("Provider transcript text");
    comes_back(vec![call, text], "no_approval_func", false).await;
}

#[tokio::test]
async fn test_informational_only_function_call_does_not_request_approval() {
    let call = informational("1", "approval_func");
    comes_back(vec![call], "approval_func", true).await;
}

#[tokio::test]
async fn test_streaming_informational_only_function_call_is_not_invoked() {
    let tool = tool("no_approval_func", &["arg1"], processed);
    let call = informational("", "no_approval_func");
    let client = FakeClient::new([vec![update(vec![call.clone()])]]);
    let play = Play::new(&client, options(std::slice::from_ref(&tool)));
    let played = play.stream().await;
    assert_eq!(tool.call_count(), 0);
    assert_eq!(played.updates.len(), 1);
    assert_eq!(played.updates[0].contents, [call], "it gets no id");
}
