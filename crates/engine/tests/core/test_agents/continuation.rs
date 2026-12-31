//! The conversation of the service in the session: it moves with each accepted answer, also when a later model call fails.

use agent_framework_core::types::Error;
use agent_framework_core::{History, Session};
use agent_framework_testkit::{FakeClient, Reply, partial, update};

use super::{QUESTION, Spy, storing, weather, weather_agent, weather_call};

/// The first answer is good, and then the service is down for each request.
async fn assert_keeps_the_conversation(first: Reply, is_streamed: bool) {
    let down = |text: &str| Reply::from(Error::other(text.to_owned()));
    let client = [first, down("service down"), down("settlement down")];
    let client = storing(FakeClient::new(client));
    let agent = weather_agent(&client, History::new(Spy::default()));
    let session = Session::new();
    let failed = agent.run(&session, [QUESTION], is_streamed).await;
    let error = failed.end.unwrap_err();
    assert_eq!(error.to_string(), "service down");
    // The third request gives the result of the tool to the service. It fails too, so nothing moves.
    assert_eq!(client.calls(), 3);
    assert_eq!(session.service_id(), Some("resp_call_1".into()));
    assert_eq!(partial(&error).messages.len(), 2);
}

#[tokio::test]
async fn test_service_storage_updates_session_handle_per_service_call_before_non_streaming_failure()
{
    let [mut first, _] = weather();
    first.conversation_id = Some("resp_call_1".to_owned());
    assert_keeps_the_conversation(first.into(), false).await;
}

/// Only the answer at the end of the stream has the conversation. The updates do not have it.
#[tokio::test]
async fn test_service_storage_updates_session_handle_per_service_call_before_streaming_failure() {
    let [mut first, _] = weather();
    first.conversation_id = Some("resp_call_1".to_owned());
    let updates = vec![update(vec![weather_call()])];
    assert_keeps_the_conversation(Reply::Both(updates, first), true).await;
}
