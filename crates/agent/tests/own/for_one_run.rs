//! A client and a history that count for one run.

use std::sync::Arc;

use agent_framework_agent::{ChatAgent, OwnKeys, RunClient, RunHistory, SessionHistory};
use agent_framework_core::types::ErrorKind;
use agent_framework_core::{
    AgentContext, AgentExt as _, ChatClient, ChatOptions, ClientInfo, History, MiddlewareSet,
    Session, SkipHistories, from_fn,
};
use agent_framework_testkit::{FakeClient, answer, in_time, saved_history, say};
use serde_json::Value;

fn named(model: &str, client: FakeClient) -> FakeClient {
    client.with_info(ClientInfo {
        model: Some(model.to_owned()),
        ..ClientInfo::default()
    })
}

fn of(client: &FakeClient) -> RunClient {
    RunClient::of(Arc::new(client.clone()) as Arc<dyn ChatClient>)
}

fn model_of(client: &FakeClient) -> Option<String> {
    client.requests().pop().unwrap().options.model
}

/// The model name of the first service means nothing to the second one.
#[tokio::test]
async fn the_model_name_comes_from_the_client_of_the_run() {
    let own = named("small", FakeClient::default());
    let other = named("large", FakeClient::default());
    let agent = ChatAgent::builder(own.clone()).build().unwrap();
    in_time(agent.run("Hi").value(of(&other))).await.unwrap();
    assert_eq!(model_of(&other).as_deref(), Some("large"));
    in_time(agent.run("Hi")).await.unwrap();
    assert_eq!(model_of(&own).as_deref(), Some("small"));

    let wanted = ChatOptions {
        model: Some("small".to_owned()),
        ..ChatOptions::default()
    };
    let run = agent.run("Hi").value(of(&other)).options(wanted);
    in_time(run).await.unwrap();
    assert_eq!(model_of(&other).as_deref(), Some("small"));
}

/// The history follows the service of the run, and the later runs still know the conversation.
#[tokio::test]
async fn a_service_of_one_run_keeps_its_conversation() {
    let mut kept = say("From the service.");
    kept.conversation_id = Some("conv".to_owned());
    let storing = FakeClient::new([kept]).with_info(ClientInfo {
        stores_by_default: true,
        ..ClientInfo::default()
    });
    let agent = ChatAgent::builder(FakeClient::default()).build().unwrap();
    let session = Session::new();
    let run = agent.run("Hi").session(&session).value(of(&storing));
    in_time(run).await.unwrap();
    assert_eq!(session.service_id(), Some("conv".into()));
    assert_eq!(saved_history(&session), []);
}

#[tokio::test]
async fn a_client_with_an_unknown_handle_is_refused() {
    let other = FakeClient::default().with_info(ClientInfo {
        session_keys: &["container"],
        ..ClientInfo::default()
    });
    let builder = ChatAgent::builder(FakeClient::default());
    let agent = builder.clone().build().unwrap();
    let error = in_time(agent.run("Hi").value(of(&other))).await;
    let error = error.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AgentInvalidRequest);
    assert!(error.message().contains("'container'"));
    assert_eq!(other.calls(), 0);
    let agent = builder.session_key("container").build().unwrap();
    in_time(agent.run("Hi").value(of(&other))).await.unwrap();
}

/// An agent below has its own model, and so it must not get the one of the outer run. The middleware can repeat the run.
#[tokio::test]
async fn an_agent_below_does_not_get_them() {
    let inner_model = FakeClient::default();
    let inner = ChatAgent::builder(inner_model.clone()).name("inner");
    let inner = inner.build().unwrap().as_tool().build().unwrap();
    let call =
        agent_framework_core::types::Content::function_call("c1", "inner", r#"{"task": "Work"}"#);
    let other = FakeClient::new([answer(vec![call]), say("First"), say("Second")]);
    let twice = from_fn(|context: &mut AgentContext, next| {
        Box::pin(async move {
            next.run(context).await?;
            context.reply.take().unwrap().finish().await?;
            next.run(context).await
        })
    });
    let agent = ChatAgent::builder(FakeClient::default()).tools(inner);
    let agent = agent.middleware(MiddlewareSet::new().with_agent(twice));
    let agent = agent.build().unwrap();
    let answer = in_time(agent.run("Hi").value(of(&other))).await.unwrap();
    assert_eq!(answer.text(), "Second");
    assert_eq!((inner_model.calls(), other.calls()), (1, 3));
}

/// A draft goes to its own place in the session. An agent below that shares the session must not see it.
#[tokio::test]
async fn a_history_of_a_run_is_apart_from_the_one_of_the_agent() {
    let seen = Arc::new(std::sync::Mutex::new(None));
    let slot = Arc::clone(&seen);
    let look = agent_framework_core::Tool::with_schema(
        "look",
        "",
        serde_json::json!({"type": "object", "properties": {}}),
        move |_: agent_framework_core::types::JsonMap, context| {
            *slot.lock().unwrap() = context.values.get::<OwnKeys>().cloned();
            std::future::ready("ok")
        },
    );
    let call = agent_framework_core::types::Content::function_call("c1", "look", "{}");
    let client = FakeClient::new([say("One"), answer(vec![call]), say("Draft"), say("Two")]);
    let agent = ChatAgent::builder(client.clone()).tools(look);
    let (agent, session) = (agent.build().unwrap(), Session::new());
    in_time(agent.run("1").session(&session)).await.unwrap();
    let draft = RunHistory::new(SessionHistory::with_id("draft"));
    let run = agent.run("Try").session(&session).value(draft);
    in_time(run).await.unwrap();
    assert!(session.contains("draft"));
    let keys = seen.lock().unwrap().take().unwrap();
    assert!(keys.histories.contains("draft"));
    in_time(agent.run("2").session(&session)).await.unwrap();
    let last = client.requests().pop().unwrap();
    assert_eq!(last.messages.visible().count(), 3);
}

/// An audit still gets each run.
#[tokio::test]
async fn a_history_that_is_only_written_stays() {
    let mut audit = History::new(SessionHistory::with_id("audit"));
    audit.load = false;
    let agent = ChatAgent::builder(FakeClient::default()).provider(audit);
    let (agent, session) = (agent.build().unwrap(), Session::new());
    let draft = RunHistory::new(SessionHistory::with_id("draft"));
    let run = agent.run("Hi").session(&session).value(draft.clone());
    in_time(run).await.unwrap();
    assert!(session.contains("audit") && session.contains("draft"));

    let same = RunHistory::new(SessionHistory::with_id("audit"));
    let error = in_time(agent.run("Hi").session(&session).value(same)).await;
    assert_eq!(error.unwrap_err().kind(), ErrorKind::InvalidValue);

    let session = Session::new();
    let run = agent.run("Hi").session(&session).value(draft);
    in_time(run.value(SkipHistories)).await.unwrap();
    assert!(session.contains("audit") && !session.contains("draft"));
    let shown = format!("{:?}", RunHistory::new(SessionHistory::with_id("x")));
    assert_eq!(shown, r#"RunHistory("x")"#);
    let _: Option<Value> = session.get("audit").unwrap();
}
