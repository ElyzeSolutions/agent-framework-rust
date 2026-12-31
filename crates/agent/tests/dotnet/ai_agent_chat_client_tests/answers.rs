//! What the caller gets.

use agent_framework_agent::AgentClient;
use agent_framework_core::types::{
    AgentResponse, ChatResponse, ChatResponseUpdate, Content, ContinuationToken, FinishReason,
    JsonMap, Message, Raw, Role, UsageDetails,
};
use agent_framework_core::{Session, StopToken};
use agent_framework_testkit::{Act, ActingAgent, FakeClient, Reply, text_updates};
use serde_json::json;

use super::{OWN, agent_of, ask, bound, ids, last, read, saying, whole};
use crate::support::{in_conversation, session_of, texts};

/// An object of a provider.
#[derive(Debug, PartialEq)]
struct Native(u8);

fn native(answer: AgentResponse) -> ActingAgent {
    ActingAgent::new(Act::Say(Box::new(answer)))
}

#[tokio::test]
async fn get_response_async_with_chat_response_raw_representation_returns_same_instance_async() {
    let agent = native(AgentResponse {
        response_id: Some("response-42".to_owned()),
        raw: Raw::new(Native(7)),
        ..AgentResponse::new(vec![Message::assistant("Hello")])
    });
    let answer = whole(&AgentClient::new(agent), ask("Hi", None)).await;
    assert_eq!(answer.raw.get(), Some(&Native(7)));
    assert_eq!(answer.conversation_id, None);
    assert_eq!(answer.response_id.as_deref(), Some("response-42"));
}

#[tokio::test]
async fn get_streaming_response_async_converts_updates_and_propagates_cancellation_token_async() {
    let agent = ActingAgent::new(Act::Stream(text_updates(
        "message-1",
        &["Hello, ", "world!"],
    )));
    let session = Session::new();
    let client = AgentClient::new(agent.clone()).with_session(session.clone());
    let (stop, mut request) = (StopToken::new(), ask("Hi", None));
    request.call.stop = stop.clone();
    let (updates, _) = read(&client, request).await;
    let run = last(&agent);
    assert_eq!(texts(&run.input), ["Hi"]);
    assert_eq!(run.session.unwrap().id(), session.id());
    assert_eq!(run.options.temperature, Some(0.25));
    let read: Vec<_> = updates.iter().map(ChatResponseUpdate::text).collect();
    assert_eq!(read, ["Hello, ", "world!"]);
    for update in &updates {
        assert_eq!(update.role, Some(Role::ASSISTANT));
        assert_eq!(update.message_id.as_deref(), Some("message-1"));
    }
    stop.stop("enough");
    assert!(run.stop.is_stopped());
}

#[tokio::test]
async fn get_streaming_response_async_with_chat_response_update_raw_representation_yields_same_instance_async()
 {
    let mut updates = text_updates("message-7", &["raw chunk"]);
    updates[0].raw = Raw::new(Native(7));
    let client = AgentClient::new(ActingAgent::new(Act::Stream(updates)));
    let (updates, _) = read(&client, ask("Hi", None)).await;
    let [update] = updates.as_slice() else {
        panic!("{updates:?}");
    };
    assert_eq!(update.raw.get(), Some(&Native(7)));
    assert_eq!(update.text(), "raw chunk");
}

#[tokio::test]
async fn get_response_async_with_bound_session_returns_stable_synthetic_conversation_id_async() {
    let agent = saying("ok");
    let make = || AgentClient::new(agent.clone()).with_session(Session::new());
    let (client, other) = (make(), make());
    let first = whole(&client, ask("Hi", None)).await.conversation_id;
    let second = whole(&client, ask("Again", None)).await.conversation_id;
    let other = whole(&other, ask("Hi", None)).await.conversation_id;
    assert!(first.is_some());
    assert_eq!(first, second);
    assert_ne!(first, other);
}

#[tokio::test]
async fn get_response_async_with_developer_supplied_conversation_id_uses_it_verbatim_async() {
    let client = AgentClient::new(saying("ok"));
    let client = client.with_conversation(Session::new(), "my-own-conversation-id");
    let answer = whole(&client.unwrap(), ask("Hi", None)).await;
    let id = answer.conversation_id.as_deref();
    assert_eq!(id, Some("my-own-conversation-id"));
}

/// The name that .NET gives to a session of another class. In Rust there is one, and it can have an id that no service knows.
#[tokio::test]
async fn get_response_async_with_non_chat_client_agent_session_reports_adapter_id_async() {
    let session = Session::new();
    session.set_service_id(Some(json!({"thread": 7})));
    let client = AgentClient::new(saying("ok"));
    let client = client.with_conversation(session, OWN).unwrap();
    let answer = whole(&client, ask("Hi", None)).await;
    assert_eq!(answer.conversation_id.as_deref(), Some(OWN));
}

#[tokio::test]
async fn get_response_async_with_bound_session_and_service_managed_response_returns_stamped_clone_async()
 {
    let reply = ChatResponse {
        raw: Raw::new(Native(7)),
        ..in_conversation("service-conversation", "Hello")
    };
    let agent = agent_of(&FakeClient::new([reply]));
    let session = session_of("service-conversation");
    let client = agent.as_client().with_conversation(session.clone(), OWN);
    let answer = whole(&client.unwrap(), ask("Hi", None)).await;
    assert_eq!(answer.conversation_id.as_deref(), Some(OWN));
    assert_eq!(answer.raw.get(), Some(&Native(7)));
    assert_eq!(session.service_id(), Some("service-conversation".into()));
}

#[tokio::test]
async fn get_response_async_when_stamping_conversation_id_preserves_every_response_member_async() {
    let properties = JsonMap::from_iter([("key".to_owned(), json!("value"))]);
    let token = JsonMap::from_iter([("token".to_owned(), json!([1, 2, 3]))]);
    let mut usage = UsageDetails::new();
    usage.set(UsageDetails::INPUT, 11);
    usage.set(UsageDetails::OUTPUT, 22);
    let expected = AgentResponse {
        response_id: Some("response-id".to_owned()),
        model: Some("model-id".to_owned()),
        created_at: Some("2024-01-02T03:04:05Z".to_owned()),
        finish_reason: Some(FinishReason::STOP),
        usage_details: Some(usage),
        additional_properties: properties,
        continuation_token: Some(ContinuationToken(token)),
        raw: Raw::new(Native(7)),
        ..AgentResponse::new(vec![Message::assistant("Hello")])
    };
    let answer = whole(&bound(&native(expected.clone())), ask("Hi", None)).await;
    assert_eq!(answer.conversation_id.as_deref(), Some(OWN));
    assert_eq!(answer.raw.get(), Some(&Native(7)));
    assert_eq!(AgentResponse::from(answer), expected);
}

/// The updates of a service that tells the id of its conversation in some of them.
fn service_updates(ids: &[Option<&str>]) -> Vec<ChatResponseUpdate> {
    let update = |(index, id): (usize, Option<&str>)| ChatResponseUpdate {
        role: Some(Role::ASSISTANT),
        message_id: Some("m-1".to_owned()),
        conversation_id: id.map(str::to_owned),
        ..ChatResponseUpdate::new(vec![Content::text(index.to_string())])
    };
    ids.iter().copied().enumerate().map(update).collect()
}

#[tokio::test]
async fn get_response_async_without_session_and_raw_conversation_id_returns_clone_without_conversation_id_async()
 {
    let reply = ChatResponse {
        raw: Raw::new(Native(7)),
        response_id: Some("response-42".to_owned()),
        ..in_conversation("service-conversation", "ok")
    };
    let client = agent_of(&FakeClient::new([reply])).as_client();
    let answer = whole(&client, ask("Hi", None)).await;
    assert_eq!(answer.conversation_id, None);
    assert_eq!(answer.raw.get(), Some(&Native(7)));
    assert_eq!(answer.response_id.as_deref(), Some("response-42"));
}

#[tokio::test]
async fn get_streaming_response_async_without_session_and_raw_conversation_ids_clears_them_on_clones_async()
 {
    let updates = service_updates(&[None, Some("svc-raw"), None, Some("svc-raw-again")]);
    let client = agent_of(&FakeClient::new([updates])).as_client();
    let (updates, answer) = read(&client, ask("Hi", None)).await;
    assert_eq!(answer.text(), "0123");
    assert!(ids(&updates).iter().all(Option::is_none), "{updates:?}");
    assert_eq!(answer.conversation_id, None);
}

/// Two turns. The second one sends back what the first one said. Gives the ids that the service got.
async fn round_trip(replies: [Reply; 2], session: Session) -> Vec<Option<String>> {
    let model = FakeClient::new(replies);
    let client = agent_of(&model).as_client();
    let client = client.with_conversation(session, OWN).unwrap();
    let (updates, answer) = read(&client, ask("Hi", None)).await;
    assert!(ids(&updates).iter().all(|id| *id == Some(OWN)));
    let reported = ChatResponse::from_updates(updates).unwrap().conversation_id;
    assert_eq!(reported.as_deref(), Some(OWN));
    assert_eq!(answer.conversation_id, reported);
    read(&client, ask("Again", reported.as_deref())).await;
    let requests = model.requests().into_iter();
    requests.map(|it| it.options.conversation_id).collect()
}

#[tokio::test]
async fn get_streaming_response_async_with_unrecognized_raw_conversation_ids_reports_adapter_id_and_accepts_it_back_async()
 {
    let first = service_updates(&[None, None, Some("svc-raw"), None]);
    let second = service_updates(&[None]);
    let sent = round_trip([first.into(), second.into()], Session::new()).await;
    assert_eq!(sent, [None, Some("svc-raw".to_owned())]);
}

#[tokio::test]
async fn get_streaming_response_async_when_service_conversation_id_changes_mid_run_still_reports_the_adapter_id_async()
 {
    let first = service_updates(&[None, Some("S2")]);
    let second = service_updates(&[None]);
    let sent = round_trip([first.into(), second.into()], session_of("S1")).await;
    assert_eq!(sent, [Some("S1".to_owned()), Some("S2".to_owned())]);
}

#[tokio::test]
async fn get_streaming_response_async_with_session_knowing_service_conversation_id_reports_adapter_id_on_every_update_async()
 {
    let known = "known-service-conversation";
    let updates = service_updates(&[Some(known), None, Some("some-other-conversation")]);
    let client = agent_of(&FakeClient::new([updates])).as_client();
    let client = client.with_conversation(session_of(known), OWN).unwrap();
    let (updates, _) = read(&client, ask("Hi", None)).await;
    assert!(ids(&updates).iter().all(|id| *id == Some(OWN)));
    let joined = ChatResponse::from_updates(updates).unwrap();
    assert_eq!(joined.conversation_id.as_deref(), Some(OWN));
    assert_eq!(joined.text(), "012");
}

#[tokio::test]
async fn get_response_async_with_unrecognized_raw_conversation_id_reports_adapter_id_and_accepts_it_back_async()
 {
    let reply = in_conversation("foreign-raw", "ok");
    let model = FakeClient::new([reply.clone(), reply]);
    let client = agent_of(&model).as_client();
    let client = client.with_conversation(Session::new(), OWN).unwrap();
    let first = whole(&client, ask("Hi", None)).await.conversation_id;
    let second = whole(&client, ask("Again", first.as_deref())).await;
    assert_eq!(first.as_deref(), Some(OWN));
    assert_eq!(second.conversation_id.as_deref(), Some(OWN));
}

#[tokio::test]
async fn get_streaming_response_async_with_bound_session_and_empty_stream_reports_conversation_id_anyway_async()
 {
    let client = bound(&ActingAgent::new(Act::Stream(Vec::new())));
    let (updates, answer) = read(&client, ask("Hi", None)).await;
    assert_eq!(ids(&updates), [Some(OWN)]);
    assert_eq!(answer.conversation_id.as_deref(), Some(OWN));
    let joined = ChatResponse::from_updates(updates).unwrap();
    assert_eq!(joined.conversation_id.as_deref(), Some(OWN));
    // .NET needs an empty message to keep the id. Here the id stays without one.
    assert_eq!(joined.messages, []);
}

#[tokio::test]
async fn get_streaming_response_async_without_session_and_empty_stream_yields_nothing_async() {
    let client = AgentClient::new(ActingAgent::new(Act::Stream(Vec::new())));
    let (updates, _) = read(&client, ask("Hi", None)).await;
    assert_eq!(updates, []);
}

#[tokio::test]
async fn get_streaming_response_async_over_chat_client_agent_streams_through_agent_pipeline_async()
{
    let model = FakeClient::new([service_updates(&[None, None])]);
    let agent = agent_of(&model).to_builder().instructions("Be brief.");
    let client = agent.build().unwrap().as_client();
    let (updates, _) = read(&client, ask("Hi", None)).await;
    let read: String = updates.iter().map(ChatResponseUpdate::text).collect();
    assert_eq!(read, "01");
    for update in updates {
        assert_eq!(update.role, Some(Role::ASSISTANT));
    }
    let sent = model.requests().pop().unwrap().options.instructions;
    assert_eq!(sent, Some("Be brief.".into()));
}
