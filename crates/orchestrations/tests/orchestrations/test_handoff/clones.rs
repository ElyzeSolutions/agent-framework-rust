//! The copy of an agent keeps all its settings.

use std::sync::{Arc, Mutex};

use agent_framework_agent::SessionHistory;
use agent_framework_core::transcript::{MessageList, Tokenizer};
use agent_framework_core::types::{Result, Role};
use agent_framework_core::{
    AgentContext, AgentExt as _, BoxFuture, ChatOptions, Compaction, CompactionContext,
    CompactionStrategy, ContextProvider, History, MiddlewareSet, Session, ToolCall, ToolChoice,
    Turn, from_fn,
};
use agent_framework_orchestrations::HandoffBuilder;
use agent_framework_testkit::{FakeClient, saved_history, say};

use super::{agent, built, mock, model};
use crate::common::streamed;

type Log<T> = Arc<Mutex<Vec<T>>>;

/// Remembers the session of each run.
struct Sessions(Log<Session>);

impl ContextProvider for Sessions {
    fn id(&self) -> &'static str {
        "test"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        self.0.lock().unwrap().push(turn.session.clone());
        Box::pin(std::future::ready(Ok(())))
    }
}

#[tokio::test]
async fn test_handoff_clone_preserves_per_service_call_history_persistence() {
    let sessions = Log::default();
    let triage = built(&model("triage", Some("specialist")), "triage");
    let triage = triage.provider(History::new(SessionHistory::new()));
    let triage = triage.provider(Sessions(Arc::clone(&sessions)));
    let triage = triage.build().unwrap();
    let specialist = mock("specialist", None);
    let builder = HandoffBuilder::new([&triage, &specialist]).start_agent(&triage);
    let builder = builder.handoff(&triage, [&specialist]);
    let workflow = builder.handoff(&specialist, [&triage]).build().unwrap();
    streamed(workflow.run("start".to_owned())).await;

    let session = sessions.lock().unwrap()[0].clone();
    let stored = saved_history(&session);
    let roles: Vec<_> = stored.iter().map(|one| one.role.clone()).collect();
    assert_eq!(roles, [Role::USER, Role::ASSISTANT]);
    let last = &stored[1].contents;
    assert!(last.iter().any(|one| one.as_function_call().is_some()));
}

#[tokio::test]
async fn test_handoff_clone_preserves_all_middleware_types() {
    let log: Log<String> = Log::default();
    let (runs, tools) = (Arc::clone(&log), Arc::clone(&log));
    let around_run = from_fn(move |context: &mut AgentContext, next| {
        runs.lock().unwrap().push(context.agent.id.to_string());
        Box::pin(async move { next.run(context).await })
    });
    let around_tool = from_fn(move |call: &mut ToolCall, next| {
        tools.lock().unwrap().push(call.tool().name().to_owned());
        Box::pin(async move { next.run(call).await })
    });
    let both = MiddlewareSet::new().with_agent(around_run);
    let one = built(&model("agent_a", Some("agent_b")), "agent_a");
    let one = one.middleware(both.with_tool(around_tool)).build().unwrap();
    let builder = HandoffBuilder::new([&one, &mock("agent_b", None)]);
    let workflow = builder.start_agent(&one).build().unwrap();
    streamed(workflow.run("start".to_owned())).await;
    assert_eq!(*log.lock().unwrap(), ["agent_a", "handoff_to_agent_b"]);
}

/// The builder makes its copy with `to_builder`, and gives it more tools.
#[tokio::test]
async fn test_handoff_clone_preserves_additional_properties() {
    let agent = built(&model("coordinator", None), "coordinator");
    let agent = agent.property("tenant", "contoso");
    let agent = agent.property("trace_tag", "triage").build().unwrap();
    let copy = agent.to_builder().property("more", 1).build().unwrap();
    let properties = copy.additional_properties();
    assert_eq!(properties["tenant"], "contoso");
    assert_eq!(properties["trace_tag"], "triage");
    assert!(copy.saves_each_call());
    assert_eq!(agent.additional_properties().len(), 2);
}

/// Writes down the size of the tools, as the counter of its agent counts it.
struct Counts(Log<u64>);

impl CompactionStrategy for Counts {
    fn name(&self) -> &'static str {
        "Counts"
    }

    fn compact<'a>(&'a self, _: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        Box::pin(std::future::ready(Ok(false)))
    }

    fn compact_with<'a>(
        &'a self,
        messages: &'a mut MessageList,
        context: &'a CompactionContext,
    ) -> BoxFuture<'a, Result<bool>> {
        self.0.lock().unwrap().push(context.fixed_tokens);
        self.compact(messages)
    }
}

struct Seven;

impl Tokenizer for Seven {
    fn count(&self, _: &str) -> u64 {
        7
    }
}

#[tokio::test]
async fn test_handoff_clone_preserves_compaction_strategy_and_tokenizer() {
    let seen = Log::default();
    let mut compaction = Compaction::new(Counts(Arc::clone(&seen)));
    compaction.tokenizer = Some(Arc::new(Seven));
    let coordinator = built(&model("coordinator", None), "coordinator");
    let coordinator = coordinator.compaction(compaction).build().unwrap();
    let builder = HandoffBuilder::new([&coordinator, &mock("specialist", None)]);
    let builder = builder.start_agent(&coordinator);
    streamed(builder.build().unwrap().run("hello".to_owned())).await;
    // The name, the description and the arguments of the one tool.
    assert_eq!(*seen.lock().unwrap(), [21]);
}

#[tokio::test]
async fn test_tool_choice_preserved_from_agent_config() {
    let wanted = ChatOptions {
        tool_choice: Some(ToolChoice::REQUIRED),
        ..ChatOptions::default()
    };
    let alone = FakeClient::new([say("Response")]);
    let one = built(&alone, "test_agent")
        .options(&wanted)
        .build()
        .unwrap();
    one.run("Test message").await.unwrap();
    let choice = alone.requests()[0].options.tool_choice.clone();
    assert_eq!(choice, Some(ToolChoice::REQUIRED));

    // The copy in a team keeps it too.
    let client = model("triage", Some("other"));
    let triage = built(&client, "triage").options(&wanted).build().unwrap();
    let other = agent(&model("other", None), "other");
    let builder = HandoffBuilder::new([&triage, &other]).start_agent(&triage);
    streamed(builder.build().unwrap().run("go".to_owned())).await;
    let choice = client.requests()[0].options.tool_choice.clone();
    assert_eq!(choice, Some(ToolChoice::REQUIRED));
}

#[tokio::test]
async fn test_context_provider_preserved_during_handoff() {
    let sessions = Log::default();
    let agent = built(&model("test_agent", None), "test_agent");
    let agent = agent.provider(Sessions(Arc::clone(&sessions)));
    let agent = agent.build().unwrap();
    let builder = HandoffBuilder::new([&agent]).start_agent(&agent);
    streamed(builder.build().unwrap().run("Test message".to_owned())).await;
    assert_eq!(sessions.lock().unwrap().len(), 1);
}
