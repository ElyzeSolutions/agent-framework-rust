//! Instructions that a context provider adds after the start of the run.

use agent_framework_core::telemetry::{Telemetry, names};
use agent_framework_core::types::{Message, Result};
use agent_framework_core::{
    AgentExt as _, BoxFuture, ChatClient as _, ChatOptions, ChatRequest, ContextProvider,
    FinishedTurn, Turn,
};
use agent_framework_telemetry::ObservedClient;
use agent_framework_testkit::{FakeClient, in_time, say};

use super::{Probe, agent};

/// Adds instructions. After the run it can ask a model something else.
struct Memory {
    adds: &'static str,
    asks: Option<(ObservedClient, Telemetry)>,
}

impl ContextProvider for Memory {
    fn id(&self) -> &'static str {
        "user-memory"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        turn.add_instructions(self.adds);
        Box::pin(std::future::ready(Ok(())))
    }

    fn after_run<'a>(&'a self, turn: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
        let Some((model, telemetry)) = &self.asks else {
            return Box::pin(std::future::ready(Ok(())));
        };
        let options = ChatOptions {
            model: Some("NestedModel".to_owned()),
            instructions: Some("Unrelated nested instructions.".into()),
            ..ChatOptions::default()
        };
        let mut request = ChatRequest::new(vec![Message::user("Nested request")], options);
        // The provider gives the values of the run on.
        request.call.values = turn.values.clone().with(telemetry.clone());
        Box::pin(async move { model.respond(request).finish().await.map(drop) })
    }
}

#[tokio::test]
async fn test_agent_instructions_include_context_provider_extensions() {
    for is_streamed in [false, true] {
        let probe = Probe::new(true);
        let agent = agent(&FakeClient::new([say("Hello")]))
            .instructions("You are a friendly assistant.")
            .provider(Memory {
                adds: "The user's name is Alice.",
                asks: None,
            })
            .build()
            .unwrap();
        let run = agent.run("Hello").value(probe.telemetry.clone());
        if is_streamed {
            in_time(run.stream().finish()).await.unwrap();
        } else {
            in_time(run).await.unwrap();
        }
        let told = probe.run().get(names::SYSTEM_INSTRUCTIONS).unwrap();
        assert!(told.contains("You are a friendly assistant."));
        assert!(told.contains("The user's name is Alice."));
    }
}

#[tokio::test]
async fn test_agent_instructions_not_overwritten_by_unrelated_nested_chat() {
    let probe = Probe::new(true);
    let nested = ObservedClient::new(FakeClient::new([say("Nested")]));
    let agent = agent(&FakeClient::new([say("Hello")]))
        .instructions("Base agent instructions.")
        .provider(Memory {
            adds: "Context-provided instructions.",
            asks: Some((nested, probe.telemetry.clone())),
        })
        .build()
        .unwrap();
    in_time(agent.run("Hello").value(probe.telemetry.clone()))
        .await
        .unwrap();
    assert_eq!(probe.spans("chat").len(), 2);
    let told = probe.run().get(names::SYSTEM_INSTRUCTIONS).unwrap();
    assert!(told.contains("Base agent instructions."));
    assert!(told.contains("Context-provided instructions."));
    assert!(!told.contains("Unrelated nested instructions."));
}
