//! What the participants see and say.

use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::Agent;
use agent_framework_core::types::Message;
use agent_framework_orchestrations::{MagenticBuilder, MagenticProgressLedger};
use agent_framework_testkit::{FakeClient, ScriptedAgent, say};

use super::FakeManager;
use crate::common::{done, outputs, pairs, streamed};

/// The agent answers one time, and its answer is an output of the workflow.
async fn check(agent: Arc<dyn Agent>, reply: &str) {
    let workflow = MagenticBuilder::new([&agent])
        .output_from([&agent])
        .manager(FakeManager::once)
        .build();
    let events = streamed(workflow.unwrap().run("task".to_owned())).await;
    let expected = pairs(&[("agentA", reply), ("magentic_orchestrator", "FINAL")]);
    assert_eq!(outputs(&events), expected);
}

#[tokio::test]
async fn test_agent_executor_invoke_with_thread_chat_client() {
    check(ScriptedAgent::saying("agentA", "thread-ok"), "thread-ok").await;
}

#[tokio::test]
async fn test_agent_executor_invoke_with_assistants_client_messages() {
    let client = FakeClient::new([say("assistants-ok")]);
    let agent = ChatAgent::builder(client).name("agentA").build();
    check(Arc::new(agent.unwrap()), "assistants-ok").await;
}

#[tokio::test]
async fn test_magentic_reset_gives_participants_a_fresh_session() {
    let manager = FakeManager::new(|look, _| {
        let speak = |text: &str| MagenticProgressLedger::speak("agentA", text);
        match look {
            1 => speak("before reset"),
            2 => speak("after reset").without_progress(),
            3 => speak("after reset"),
            _ => MagenticProgressLedger::satisfied(),
        }
    });
    let client = FakeClient::new([say("reply-1"), say("reply-2")]);
    let agent = ChatAgent::builder(client.clone()).name("agentA").build();
    let own = manager.clone();
    let builder = MagenticBuilder::new([Arc::new(agent.unwrap())]);
    let builder = builder.manager(move || own.clone()).max_stalls(0);
    done(builder.build().unwrap().run("test reset".to_owned())).await;
    assert_eq!(manager.looks(), 4);
    let requests = client.requests();
    let texts = requests.iter().map(|request| {
        let messages = request.messages.visible();
        messages.map(Message::text).collect::<Vec<_>>()
    });
    assert_eq!(
        texts.collect::<Vec<_>>(),
        [["before reset"], ["after reset"]]
    );
}
