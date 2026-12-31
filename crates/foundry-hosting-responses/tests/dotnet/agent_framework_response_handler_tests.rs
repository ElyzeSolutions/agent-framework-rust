//! `AgentFrameworkResponseHandlerTests.cs`: which agent answers, and what it knows of the conversation.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::ChatResponse;
use agent_framework_core::{ChatRequest, ClientInfo};
use agent_framework_foundry_hosting_responses::HistorySource;
use agent_framework_harness::HarnessBuilder;
use agent_framework_testkit::{FakeClient, Reply as Said, say};
use serde_json::{Value, json};

use crate::support::approvals::TALK;
use crate::support::models::{heard, kept, store_options, threads};
use crate::support::{Caller, host, says};

fn talk() -> Value {
    json!({"conversation": TALK})
}

/// A host has one agent. No field of a request can name another one.
#[tokio::test]
async fn create_async_request_names_another_agent_is_answered_by_the_hosted_agent_async() {
    let agent = says("hosted");
    let caller = Caller::local(host(&agent));
    let selectors = [
        json!({"model": "other-agent"}),
        json!({"agent_reference": {"type": "agent_reference", "name": "other-agent"}}),
        json!({"metadata": {"entity_id": "other-agent"}}),
    ];
    for (number, selector) in selectors.into_iter().enumerate() {
        let reply = caller.say_with("Hello", false, selector).await;
        reply.complete();
        assert_eq!(reply.text(), "hosted");
        assert_eq!(agent.requests().len(), number + 1);
    }
}

fn harness(client: &FakeClient) -> ChatAgent {
    let harness = HarnessBuilder::new(client.clone())
        .without_file_memory()
        .without_web_search();
    harness.build().unwrap()
}

/// The harness saves its history after each request to the model. The host keeps the conversation, so each text is there one time.
#[tokio::test]
async fn create_async_harness_local_history_completes_both_turns_without_service_storage_async() {
    let client = FakeClient::new([say("answer"), say("other")]).with_info(ClientInfo {
        stores_by_default: true,
        ..ClientInfo::default()
    });
    let (host, _) = kept(harness(&client), HistorySource::Host);
    let caller = Caller::local(host);
    for text in ["first question", "second question"] {
        caller.say_with(text, false, talk()).await.complete();
    }
    let second = &heard(&client)[1];
    for text in ["first question", "answer", "second question"] {
        let count = second.iter().filter(|heard| *heard == text).count();
        assert_eq!(count, 1, "{second:?}");
    }
    assert_eq!(threads(&client), [None, None]);
    assert_eq!(store_options(&client), [Some(false), Some(false)]);
}

/// The service keeps the turn although nobody wants it. The harness itself refuses this, and the caller does not get the text of an
/// error of the agent.
#[tokio::test]
async fn create_async_harness_service_stored_conversation_id_still_fails_the_request_async() {
    let stores = |_: &ChatRequest| {
        let mut answer: ChatResponse = say("answer");
        answer.conversation_id = Some("conv-downstream".to_owned());
        answer
    };
    let client = FakeClient::new([Said::decide(stores)]);
    let (host, sessions) = kept(harness(&client), HistorySource::Host);
    let reply = Caller::local(host)
        .say_with("first question", false, talk())
        .await;
    reply.assert_broken();
    assert!(!reply.body.contains("conv-downstream"));
    // Only the answer that failed has a session. The conversation does not go on from it.
    let names = sessions.names();
    assert!(
        names.iter().all(|name| name.starts_with("caresp_")),
        "{names:?}"
    );
}
