use agent_framework_copilotstudio::Activity;
use agent_framework_core::types::{AgentResponseUpdate, ErrorKind, FinishReason, Message, Result};
use agent_framework_core::{AgentExt, Session};
use agent_framework_testkit::Logs;
use agent_framework_transport::{TransportError, TransportErrorKind};
use futures_util::StreamExt as _;
use http::StatusCode;
use serde_json::{Value, json};

use crate::service::{Service, activity, events, question, started};

const TIME: &str = "2026-01-02T03:04:05+00:00";

fn known_conversation() -> Session {
    let session = Session::new();
    session.set_service_id(Some("conversation-42".into()));
    session
}

/// The updates of one streamed run in a known conversation.
async fn updates(service: &Service) -> Vec<Result<AgentResponseUpdate>> {
    let session = known_conversation();
    let stream = service.agent().run("hello").session(&session).stream();
    stream.collect().await
}

#[test]
fn deserialize_session_non_object_state_throws_argument_exception_async() {
    for json in ["null", "[]", "\"conversation-42\""] {
        assert!(serde_json::from_str::<Session>(json).is_err(), "{json}");
    }
}

#[tokio::test]
async fn incompatible_session_is_rejected_before_contacting_service_async() {
    // A session has one type here. What another agent left in it can still be no conversation of Copilot Studio.
    let service = Service::default();
    let session = Session::new();
    session.set_service_id(Some(json!({ "context_id": "foreign" })));
    let whole = service.agent().run("hello").session(&session).await;
    let stream = service.agent().run("hello").session(&session).stream();
    for error in [whole.unwrap_err(), stream.finish().await.unwrap_err()] {
        assert_eq!(error.kind(), ErrorKind::AgentInvalidRequest);
        assert!(
            error
                .to_string()
                .contains("service_session_id to be a string")
        );
    }
    assert_eq!(service.requests().len(), 0);
}

#[tokio::test]
async fn run_starts_and_reuses_conversation_async() {
    for (is_streamed, kind) in [(false, "message"), (true, "typing")] {
        let service = Service::default()
            .then(&[started("conversation-42")])
            .then(&[activity(kind, "first answer", "answer-1")])
            .then(&[activity(kind, "second answer", "answer-2")]);
        let (agent, session) = (service.agent(), Session::new());
        let lines = vec![Message::user("first line"), Message::user("second line")];
        let mut answers = Vec::new();
        for input in [lines, vec![Message::user("follow up")]] {
            let run = agent.run(input).session(&session);
            let answer = if is_streamed {
                run.stream().finish().await
            } else {
                run.await
            };
            let answer = answer.unwrap();
            assert_eq!(answer.finish_reason, Some(FinishReason::STOP));
            answers.push((answer.text(), answer.response_id.unwrap()));
        }
        let expected = [("first answer", "answer-1"), ("second answer", "answer-2")];
        assert_eq!(
            answers,
            expected.map(|(text, id)| (text.to_owned(), id.to_owned()))
        );
        assert_eq!(session.service_id(), Some("conversation-42".into()));
        let requests = service.requests();
        let [(start, body), (first, asked), (second, followed)] = &requests[..] else {
            panic!("three requests, not {requests:?}");
        };
        assert_eq!(
            (start.as_str(), body),
            (
                "conversations",
                &json!({ "emitStartConversationEvent": true })
            )
        );
        assert_eq!(
            (first.as_str(), second),
            ("conversations/conversation-42", first)
        );
        assert_eq!(question(asked), "first line\nsecond line");
        assert_eq!(question(followed), "follow up");
    }
}

fn described(kind: &str) -> Value {
    json!({
        "type": kind, "text": "Hello", "id": "activity-1", "timestamp": TIME,
        "from": { "name": "bot" }, "channelMark": "webchat",
    })
}

#[tokio::test]
async fn process_activity_non_streaming_maps_activity_metadata_to_chat_message_async() {
    let service = Service::default().then(&[described("message")]);
    let answer = service
        .agent()
        .run("hello")
        .session(&known_conversation())
        .await
        .unwrap();
    let [message] = &answer.messages[..] else {
        panic!("one message");
    };
    assert_eq!(message.message_id.as_deref(), Some("activity-1"));
    assert_eq!(message.author_name.as_deref(), Some("bot"));
    assert_eq!(answer.created_at.as_deref(), Some(TIME));
    let raw = message.raw.get::<Activity>().unwrap();
    assert_eq!(Value::Object(raw.fields().clone()), described("message"));
    assert_eq!(
        message.additional_properties.get("channelMark"),
        Some(&json!("webchat"))
    );
    assert_eq!(message.additional_properties.len(), 1);
}

#[tokio::test]
async fn process_activity_no_activity_properties_leaves_additional_properties_null_async() {
    let service = Service::default()
        .then(&[activity("message", "Hello", "activity-1")])
        .then(&[activity("typing", "Hello", "activity-1")]);
    let answer = service
        .agent()
        .run("hello")
        .session(&known_conversation())
        .await
        .unwrap();
    assert!(answer.messages[0].additional_properties.is_empty());
    assert_eq!(
        updates(&service).await[0]
            .as_ref()
            .unwrap()
            .additional_properties,
        None
    );
}

#[tokio::test]
async fn process_activity_filters_activities_and_warns_when_enabled_async() {
    for (is_streamed, accepted, ignored) in
        [(false, "message", "typing"), (true, "typing", "message")]
    {
        let logs = Logs::start();
        let service = Service::default().then(&[
            json!({ "type": accepted, "text": " \t" }),
            json!({ "type": ignored, "text": "other mode" }),
            json!({ "type": "trace", "text": "unknown" }),
            json!({ "type": "trace" }),
            json!({ "type": accepted, "text": "answer" }),
        ]);
        let session = known_conversation();
        let run = service.agent();
        let run = run.run("hello").session(&session);
        let answer = if is_streamed {
            run.stream().finish().await
        } else {
            run.await
        };
        let answer = answer.unwrap();
        assert_eq!(answer.text(), "answer");
        assert_eq!(answer.messages.len(), 1);
        assert_eq!(answer.messages[0].author_name, None);
        // The other form of the same answer comes in each run. Only a type that nobody knows is a surprise.
        assert_eq!(logs.warnings(), ["Unknown activity type 'trace' received."]);
    }
}

#[tokio::test]
async fn process_activity_streaming_maps_activity_metadata_to_chat_message_async() {
    let service = Service::default().then(&[described("typing")]);
    let updates = updates(&service).await;
    let update = updates[0].as_ref().unwrap();
    assert_eq!(update.message_id.as_deref(), Some("activity-1"));
    assert_eq!(update.created_at.as_deref(), Some(TIME));
    let raw = update.raw.get::<Activity>().unwrap();
    assert_eq!(Value::Object(raw.fields().clone()), described("typing"));
}

#[tokio::test]
async fn create_agent_response_populates_response_metadata() {
    let service = Service::default().then(&[described("message")]);
    let answer = service
        .agent()
        .run("hello")
        .session(&known_conversation())
        .await
        .unwrap();
    assert_eq!(answer.agent_id.as_deref(), Some("agent-1"));
    assert_eq!(answer.response_id.as_deref(), Some("activity-1"));
    assert_eq!(answer.created_at.as_deref(), Some(TIME));
    assert_eq!(answer.finish_reason, Some(FinishReason::STOP));
    assert_eq!(
        answer.raw.get::<Activity>().unwrap().id(),
        Some("activity-1")
    );
    assert_eq!(
        answer.additional_properties.get("channelMark"),
        Some(&json!("webchat"))
    );
    assert_eq!(answer.text(), "Hello");
}

#[tokio::test]
async fn create_agent_response_no_messages_reports_successful_completion() {
    let service = Service::default().then(&[]);
    let answer = service
        .agent()
        .run("hello")
        .session(&known_conversation())
        .await
        .unwrap();
    assert_eq!(answer.agent_id.as_deref(), Some("agent-1"));
    assert_eq!(answer.finish_reason, Some(FinishReason::STOP));
    assert_eq!((answer.response_id, answer.created_at), (None, None));
    assert_eq!(answer.messages.len(), 0);
}

#[tokio::test]
async fn create_agent_response_updates_sets_finish_reason_on_terminal_update_only_async() {
    let mut last = described("typing");
    last["id"] = "m2".into();
    let service = Service::default().then(&[activity("typing", "part 1", "m1"), last]);
    let updates = updates(&service).await;
    let [Ok(first), Ok(second)] = &updates[..] else {
        panic!("two updates, not {updates:?}");
    };
    assert_eq!(first.agent_id.as_deref(), Some("agent-1"));
    assert_eq!(first.message_id.as_deref(), Some("m1"));
    assert_eq!(first.finish_reason, None);
    assert_eq!(second.message_id.as_deref(), Some("m2"));
    assert_eq!(second.response_id.as_deref(), Some("m2"));
    assert_eq!(second.author_name.as_deref(), Some("bot"));
    assert_eq!(second.created_at.as_deref(), Some(TIME));
    assert_eq!(second.raw.get::<Activity>().unwrap().id(), Some("m2"));
    let properties = second.additional_properties.as_ref().unwrap();
    assert_eq!(properties.get("channelMark"), Some(&json!("webchat")));
    assert_eq!(second.finish_reason, Some(FinishReason::STOP));
}

#[tokio::test]
async fn create_agent_response_updates_source_faults_mid_stream_emits_received_content_then_throws_async()
 {
    let boom = TransportError::new(TransportErrorKind::Interrupted, "stream failed");
    let part = events(&[activity("typing", "partial", "m1")]);
    let service = Service::default().then_parts(StatusCode::OK, vec![Ok(part.into()), Err(boom)]);
    let updates = updates(&service).await;
    let [Ok(update), Err(error)] = &updates[..] else {
        panic!("one update and an error, not {updates:?}");
    };
    assert_eq!(update.message_id.as_deref(), Some("m1"));
    assert_eq!(update.finish_reason, None);
    assert!(error.to_string().contains("stream failed"));
}

#[tokio::test]
async fn create_agent_response_updates_single_message_sets_finish_reason_async() {
    let service = Service::default().then(&[activity("typing", "only", "m1")]);
    let updates = updates(&service).await;
    assert_eq!(updates.len(), 1);
    assert_eq!(
        updates[0].as_ref().unwrap().finish_reason,
        Some(FinishReason::STOP)
    );
}
