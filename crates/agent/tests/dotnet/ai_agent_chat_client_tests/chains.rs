//! Over a real agent: its service keeps the conversation, it saves its history after each call, or another agent is around it.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::ChatResponseUpdate;
use agent_framework_core::{AgentExt as _, Session};
use agent_framework_engine::LOCAL_HISTORY_CONVERSATION;
use agent_framework_testkit::{FakeClient, in_time, say, text_updates};

use super::{OWN, agent_of, ask, ids, read, whole};
use crate::support::in_conversation;

#[tokio::test]
async fn get_response_async_over_service_managed_chat_client_agent_reports_configured_id_not_service_id_async()
 {
    for id in [Some("dev-conversation"), None] {
        let session = Session::new();
        let client = agent_of(&FakeClient::new([in_conversation("svc", "ok")])).as_client();
        let client = match id {
            Some(id) => client.with_conversation(session.clone(), id).unwrap(),
            None => client.with_session(session.clone()),
        };
        let answer = whole(&client, ask("Hi", None)).await;
        assert_eq!(session.service_id(), Some("svc".into()));
        let reported = answer.conversation_id.unwrap();
        assert_ne!(reported, "svc");
        assert!(id.is_none_or(|id| id == reported));
    }
}

#[tokio::test]
async fn get_response_async_over_service_managed_chat_client_agent_continues_the_service_conversation_across_turns_async()
 {
    let reply = in_conversation("svc", "Response from the service.");
    let (model, session) = (FakeClient::new([reply.clone(), reply]), Session::new());
    let client = agent_of(&model).as_client();
    let client = client.with_conversation(session.clone(), OWN).unwrap();
    let first = whole(&client, ask("Hi", None)).await.conversation_id;
    let second = whole(&client, ask("Again", first.as_deref())).await;
    assert_eq!(session.service_id(), Some("svc".into()));
    assert_eq!(first.as_deref(), Some(OWN));
    assert_eq!(second.conversation_id.as_deref(), Some(OWN));
    let sent = model.requests().into_iter();
    let sent: Vec<_> = sent.map(|it| it.options.conversation_id).collect();
    assert_eq!(sent, [None, Some("svc".to_owned())]);
}

/// An agent that saves its history after each call, and its model.
fn saving_each_call() -> (ChatAgent, FakeClient) {
    let updates = text_updates("message-1", &["Streamed ", "from the service."]);
    let updates: Vec<_> = updates.into_iter().map(ChatResponseUpdate::from).collect();
    let model = FakeClient::new([updates.clone(), updates]);
    let agent = ChatAgent::builder(model.clone()).save_each_call(true);
    (agent.build().unwrap(), model)
}

#[tokio::test]
async fn get_response_async_over_agent_persisting_history_per_service_call_never_reports_local_history_sentinel_async()
 {
    let (agent, _) = saving_each_call();
    let own = agent.as_client().with_conversation(Session::new(), OWN);
    let own = whole(&own.unwrap(), ask("Hi", None)).await;
    assert_eq!(own.conversation_id.as_deref(), Some(OWN));
    let made = agent.as_client().with_session(Session::new());
    let made = whole(&made, ask("Hi", None)).await.conversation_id;
    assert_ne!(made.unwrap(), LOCAL_HISTORY_CONVERSATION);
}

#[tokio::test]
async fn get_streaming_response_async_over_agent_persisting_history_per_service_call_never_reports_local_history_sentinel_async()
 {
    let (agent, _) = saving_each_call();
    let client = agent.as_client().with_conversation(Session::new(), OWN);
    let (updates, answer) = read(&client.unwrap(), ask("Hi", None)).await;
    assert!(ids(&updates).iter().all(|id| *id == Some(OWN)));
    assert_eq!(answer.conversation_id.as_deref(), Some(OWN));
    assert_eq!(answer.text(), "Streamed from the service.");
}

#[tokio::test]
async fn get_response_async_without_session_over_agent_persisting_history_per_service_call_never_reports_local_history_sentinel_async()
 {
    let (agent, _) = saving_each_call();
    let answer = whole(&agent.as_client(), ask("Hi", None)).await;
    assert_eq!(answer.conversation_id, None);
}

#[tokio::test]
async fn get_streaming_response_async_without_session_over_agent_persisting_history_per_service_call_never_reports_local_history_sentinel_async()
 {
    let (agent, _) = saving_each_call();
    let (updates, answer) = read(&agent.as_client(), ask("Hi", None)).await;
    assert_ne!(updates, []);
    assert!(ids(&updates).iter().all(Option::is_none), "{updates:?}");
    assert_eq!(answer.conversation_id, None);
}

/// Two turns of an agent around the client. Gives how many messages the innermost model got each time.
async fn two_turns(outer: &ChatAgent, session: &Session, model: &FakeClient) -> Vec<usize> {
    for text in ["Hi", "Again"] {
        in_time(outer.run(text).session(session)).await.unwrap();
    }
    let sent = model.requests().into_iter();
    sent.map(|request| request.messages.len()).collect()
}

fn outer(client: agent_framework_agent::AgentClient) -> ChatAgent {
    ChatAgent::builder(client).build().unwrap()
}

#[tokio::test]
async fn as_ai_agent_over_stateless_client_runs_two_turns_without_rejecting_the_raw_id_async() {
    let reply = in_conversation("svc", "Response from the service.");
    let (model, session) = (FakeClient::new([reply.clone(), reply]), Session::new());
    let outer = outer(agent_of(&model).as_client());
    // The outer agent keeps the conversation, and sends it again.
    assert_eq!(two_turns(&outer, &session, &model).await, [1, 3]);
    assert_eq!(session.service_id(), None);
    let sent = model.requests().into_iter();
    let mut sent = sent.map(|request| request.options.conversation_id);
    assert!(sent.all(|id| id.is_none()));
}

#[tokio::test]
async fn as_ai_agent_over_stateless_client_with_per_service_call_persistence_runs_two_turns_without_rejecting_the_sentinel_async()
 {
    let (agent, model) = saving_each_call();
    let session = Session::new();
    let sent = two_turns(&outer(agent.as_client()), &session, &model).await;
    assert_eq!(sent, [1, 3]);
    assert_eq!(session.service_id(), None);
}

#[tokio::test]
async fn as_ai_agent_over_bound_client_continues_the_inner_session_across_turns_async() {
    let model = FakeClient::new([say("one"), say("two")]);
    let client = agent_of(&model).as_client();
    let client = client.with_conversation(Session::new(), OWN).unwrap();
    let session = Session::new();
    // The inner session has the first two messages, and the outer agent sends one new message each time.
    assert_eq!(two_turns(&outer(client), &session, &model).await, [1, 3]);
    assert_eq!(session.service_id(), Some(OWN.into()));
}
