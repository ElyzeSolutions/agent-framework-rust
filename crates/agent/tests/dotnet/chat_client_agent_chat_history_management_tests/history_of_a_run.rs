//! A history that counts for one run.

use agent_framework_agent::RunHistory;
use agent_framework_core::ChatOptions;
use agent_framework_core::types::ErrorKind;

use agent_framework_testkit::Reply;

use super::*;
use crate::support::{Probe, broken};

#[tokio::test]
async fn run_async_uses_override_chat_history_provider_when_provided_via_additional_properties_async()
 {
    let (own, seen) = (Seen::default(), Seen::default());
    let client = FakeClient::new([say("response")]);
    let shelf = |seen: &Seen, old: &str| Shelf {
        id: "shelf",
        old: vec![Message::user(old)],
        seen: seen.clone(),
    };
    let agent = ChatAgent::builder(client.clone()).instructions("test instructions");
    let agent = agent.provider(History::new(shelf(&own, "Not this one")));
    let (agent, session) = (agent.build().unwrap(), Session::new());
    let of_run = RunHistory::new(shelf(&seen, "Existing Chat History"));
    let run = agent.run("test").session(&session).value(of_run);
    play(run, false).await.unwrap();
    assert_eq!(sent(&client), ["Existing Chat History", "test"]);
    assert_eq!(seen.take(), ["load", "save test|response"]);
    assert_eq!(own.take(), [""; 0]);
    // The next run has the history of the agent again.
    play(agent.run("test").session(&session), false)
        .await
        .unwrap();
    assert_eq!(own.take().first().map(String::as_str), Some("load"));
}

/// The store itself hears nothing: it loads and saves. A provider hears of the failure.
#[tokio::test]
async fn run_async_notifies_chat_history_provider_on_failure_async() {
    let (seen, saved) = (Seen::default(), Seen::default());
    let shelf = Shelf {
        id: "shelf",
        old: Vec::new(),
        seen: saved.clone(),
    };
    let agent = ChatAgent::builder(FakeClient::new([Reply::from(broken())]))
        .provider(History::new(shelf))
        .provider(Probe::quiet("memory", &seen));
    let (agent, session) = (agent.build().unwrap(), Session::new());
    let end = play(agent.run("test").session(&session), false).await;
    assert_eq!(end.unwrap_err().message(), broken().message());
    assert_eq!(saved.take(), ["load"]);
    let expected = [
        "memory before test",
        "memory failed test: The service is down.",
    ];
    assert_eq!(seen.take(), expected);
}

#[tokio::test]
async fn run_async_rejects_history_override_for_service_conversation_async() {
    let (seen, client) = (Seen::default(), FakeClient::default());
    let agent = ChatAgent::builder(client.clone()).build().unwrap();
    let shelf = Shelf {
        id: "shelf",
        old: Vec::new(),
        seen: seen.clone(),
    };
    let options = ChatOptions {
        conversation_id: Some("service-conversation".to_owned()),
        ..ChatOptions::default()
    };
    let session = Session::new();
    let run = agent.run("Hello").session(&session).options(options);
    let error = play(run.value(RunHistory::new(shelf)), false).await;
    let error = error.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AgentInvalidRequest);
    assert!(error.message().contains("the history that overrides"));
    assert_eq!(seen.take(), [""; 0]);
    assert_eq!(client.calls(), 0);
}
