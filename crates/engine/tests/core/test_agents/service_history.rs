//! The service keeps the conversation. The histories of the program are only written, after each model call.

use agent_framework_core::types::ErrorKind;
use agent_framework_core::{History, Session};
use agent_framework_testkit::{FakeClient, Logs, TestAgent, say};
use serde_json::json;

use super::{
    ANSWER, CONVERSATION, QUESTION, Spy, lookup_weather, spied, stored, storing, weather,
    weather_agent,
};

fn unread_warnings(logs: &Logs) -> usize {
    let warnings = logs.warnings().into_iter();
    warnings
        .filter(|text| text.contains("load_messages"))
        .count()
}

#[tokio::test]
async fn test_per_service_call_persistence_uses_real_service_storage_when_client_stores_by_default()
{
    let logs = Logs::start();
    let spy = Spy::default();
    let [first, mut last] = stored(weather());
    last.response_id = Some("resp_call_2".to_owned());
    let client = storing(FakeClient::new([first, last]));
    let agent = weather_agent(&client, History::new(spy.clone()));
    let session = Session::new();
    let played = agent.run(&session, [QUESTION], false).await;
    assert_eq!(played.response().text(), ANSWER);
    let id = played.response().response_id.as_deref();
    assert_eq!(id, Some("resp_call_2"));
    assert_eq!(client.calls(), 2);
    assert_eq!(spy.counts(), (0, 2));
    assert_eq!(unread_warnings(&logs), 1);
    assert_eq!(session.service_id(), Some(CONVERSATION.into()));
}

#[tokio::test]
async fn test_psc_flag_on_stores_by_default_persists_after_each_service_call() {
    for is_streamed in [false, true] {
        let logs = Logs::start();
        let spy = Spy::default();
        let client = storing(spied(&spy, stored(weather())));
        let agent = weather_agent(&client, History::new(spy.clone()));
        let session = Session::new();
        let played = agent.run(&session, [QUESTION], is_streamed).await;
        assert_eq!(played.response().text(), ANSWER);
        assert_eq!(client.calls(), 2);
        assert_eq!(spy.log().saves_before_call, [0, 1]);
        assert_eq!(spy.counts(), (0, 2));
        assert_eq!(unread_warnings(&logs), 1);
        assert_eq!(session.service_id(), Some(CONVERSATION.into()));
    }
}

#[tokio::test]
async fn test_psc_flag_on_store_only_provider_no_load_no_warning() {
    for is_streamed in [false, true] {
        let logs = Logs::start();
        let spy = Spy::default();
        let client = storing(spied(&spy, stored(weather())));
        let agent = weather_agent(&client, History::new(spy.clone()).write_only());
        let played = agent.run(&Session::new(), [QUESTION], is_streamed).await;
        assert!(played.end.is_ok());
        assert_eq!(spy.log().saves_before_call, [0, 1]);
        assert_eq!(spy.counts(), (0, 2));
        assert_eq!(unread_warnings(&logs), 0);
    }
}

#[tokio::test]
async fn test_psc_flag_on_store_none_treated_as_absent() {
    for is_streamed in [false, true] {
        let logs = Logs::start();
        let spy = Spy::default();
        let client = storing(spied(&spy, stored(weather())));
        let mut agent = weather_agent(&client, History::new(spy.clone()));
        agent.options.store = None;
        let session = Session::new();
        let played = agent.run(&session, [QUESTION], is_streamed).await;
        assert!(played.end.is_ok());
        assert_eq!(spy.log().saves_before_call, [0, 1]);
        assert_eq!(spy.counts(), (0, 2));
        assert_eq!(session.service_id(), Some(CONVERSATION.into()));
        assert_eq!(unread_warnings(&logs), 1);
        let requests = client.requests();
        assert!(requests.iter().all(|one| one.options.store.is_none()));
    }
}

#[tokio::test]
async fn test_psc_flag_off_stores_by_default_persists_once_at_end() {
    for is_streamed in [false, true] {
        let spy = Spy::default();
        let client = storing(spied(&spy, stored(weather())));
        let agent =
            TestAgent::new(&client, &[lookup_weather()]).provider(History::new(spy.clone()));
        let session = Session::new();
        let played = agent.run(&session, [QUESTION], is_streamed).await;
        assert!(played.end.is_ok());
        assert_eq!(spy.log().saves_before_call, [0, 0]);
        assert_eq!(spy.log().saves, 1);
        assert_eq!(session.service_id(), Some(CONVERSATION.into()));
    }
}

#[tokio::test]
async fn test_psc_flag_on_storing_with_existing_conversation_id_does_not_raise() {
    for is_streamed in [false, true] {
        let spy = Spy::default();
        let client = storing(FakeClient::new(stored(weather())));
        let mut agent = weather_agent(&client, History::new(spy.clone()));
        agent.options.conversation_id = Some("existing_conversation".to_owned());
        let session = Session::new();
        let played = agent.run(&session, [QUESTION], is_streamed).await;
        assert_eq!(played.response().text(), ANSWER);
        assert_eq!(spy.counts(), (0, 2));
        let id = client.requests()[0].options.conversation_id.clone();
        assert_eq!(id.as_deref(), Some("existing_conversation"));
        assert_eq!(session.service_id(), Some(CONVERSATION.into()));
    }
}

#[tokio::test]
async fn test_psc_flag_on_storing_two_runs_same_session() {
    for is_streamed in [false, true] {
        let spy = Spy::default();
        let answers = stored(weather()).into_iter().chain(stored(weather()));
        let client = storing(spied(&spy, answers));
        let agent = weather_agent(&client, History::new(spy.clone()));
        let session = Session::new();
        for (question, saves) in [(QUESTION, 2), ("And in Portland?", 4)] {
            let played = agent.run(&session, [question], is_streamed).await;
            assert!(played.end.is_ok());
            assert_eq!(spy.counts(), (0, saves));
            assert_eq!(session.service_id(), Some(json!(CONVERSATION)));
        }
        assert_eq!(spy.log().saves_before_call, [0, 1, 2, 3]);
    }
}

#[tokio::test]
async fn test_psc_flag_on_storing_without_conversation_id_warns_every_call() {
    for is_streamed in [false, true] {
        let logs = Logs::start();
        let spy = Spy::default();
        let client = storing(FakeClient::new(weather()));
        let agent = weather_agent(&client, History::new(spy.clone()));
        let session = Session::new();
        let played = agent.run(&session, [QUESTION], is_streamed).await;
        assert!(played.end.is_ok());
        assert_eq!(spy.log().saves, 2);
        assert_eq!(session.service_id(), None);
        let warnings = logs.warnings().into_iter();
        let missing = warnings.filter(|text| text.contains("returned no conversation_id"));
        assert_eq!(missing.count(), 2);
    }
}

const REFUSED: &str = "require_per_service_call_history_persistence cannot be used";

#[tokio::test]
async fn test_per_service_call_persistence_rejects_real_service_conversation_id() {
    for is_streamed in [false, true] {
        let spy = Spy::default();
        let mut hello = say("Hello");
        hello.conversation_id = Some(CONVERSATION.to_owned());
        let client = storing(FakeClient::new([hello]));
        let mut agent = weather_agent(&client, History::new(spy.clone()));
        agent.options.store = Some(false);
        let session = Session::new();
        let error = agent.run(&session, ["Hello"], is_streamed).await.end;
        let error = error.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ChatClientInvalidResponse);
        assert!(error.to_string().contains(REFUSED), "{error}");
        assert_eq!(spy.log().saves, 0);
        assert_eq!(session.service_id(), None);
    }
}

#[tokio::test]
async fn test_per_service_call_persistence_rejects_existing_conversation_id_when_service_not_storing_history()
 {
    for is_streamed in [false, true] {
        let client = FakeClient::new([say("Hello")]);
        let mut agent = weather_agent(&client, History::new(Spy::default()));
        agent.options.store = Some(false);
        agent.options.conversation_id = Some("existing_conversation".to_owned());
        let played = agent.run(&Session::new(), ["Hello"], is_streamed).await;
        let error = played.end.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::AgentInvalidRequest);
        assert!(error.to_string().contains(REFUSED), "{error}");
        assert_eq!(client.calls(), 0);
    }
}
