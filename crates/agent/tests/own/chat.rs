//! The agent: one run from the request of a caller to the saved history.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_agent::{ChatAgent, OwnKeys, SessionHistory, run_end};
use agent_framework_core::transcript::MessageList;
use agent_framework_core::types::{Content, Error, ErrorKind, FunctionCall, Message, Result};
use agent_framework_core::{
    Agent, AgentContext, AgentExt, AgentInfo, ContextProvider, History, MiddlewareSet, Session,
    StopToken, Tool, ToolContext, Turn, from_fn,
};
use agent_framework_engine::RunEnd;
use agent_framework_testkit::{FakeClient, Reply, answer, in_time, say, tool, update};
use futures_util::StreamExt;
use serde_json::json;

use crate::support::{Log, Noting};

fn call(name: &str) -> Content {
    FunctionCall::new("c1", name, r#"{"city": "Bern"}"#).into()
}

fn with_history(client: &FakeClient) -> ChatAgent {
    let builder = ChatAgent::builder(client.clone()).name("guide");
    builder
        .provider(History::new(SessionHistory::new()))
        .build()
        .unwrap()
}

fn texts(client: &FakeClient, request: usize) -> Vec<String> {
    let request = &client.requests()[request];
    let entries = request.messages.entries().iter();
    entries.map(|entry| entry.message.text()).collect()
}

#[tokio::test]
async fn a_run_calls_tools_and_the_next_run_knows_it() {
    let weather = tool("weather", &["city"], |values| {
        format!("sunny in {}", values["city"])
    });
    let replies = [
        answer(vec![call("weather")]),
        say("It is sunny."),
        say("Bern."),
    ];
    let client = FakeClient::new(replies);
    let builder = ChatAgent::builder(client.clone()).instructions("Be short.");
    let agent = builder
        .tools(weather)
        .provider(History::new(SessionHistory::new()))
        .build()
        .unwrap();
    let session = Session::new();
    let first = in_time(agent.run("Weather?").session(&session))
        .await
        .unwrap();
    assert_eq!(first.text(), "It is sunny.");
    assert_eq!(first.messages.len(), 3);
    assert_eq!(run_end(&first), Some(RunEnd::Answered));
    in_time(agent.run("Where?").session(&session))
        .await
        .unwrap();
    assert_eq!(client.requests()[2].messages.entries().len(), 5);
    assert_eq!(texts(&client, 2)[4], "Where?");
}

#[tokio::test]
async fn a_stream_gives_the_same_answer_and_saves_the_same_history() {
    let client = FakeClient::new([say("one"), say("two")]);
    let agent = with_history(&client);
    let session = Session::new();
    let mut stream = agent.run("a").session(&session).stream();
    let mut seen = String::new();
    while let Some(update) = in_time(stream.next()).await {
        let update = update.unwrap();
        assert_eq!(update.author_name.as_deref(), Some("guide"));
        assert_eq!(update.agent_id.as_deref(), Some(&*agent.info().id));
        seen.push_str(&update.text());
    }
    assert_eq!(seen, "one");
    // The end of the stream is enough, nobody has to ask for the answer.
    in_time(agent.run("b").session(&session)).await.unwrap();
    assert_eq!(texts(&client, 1), ["a", "one", "b"]);
}

#[tokio::test]
async fn a_failed_run_saves_nothing_and_frees_the_session() {
    let refused = Error::new(ErrorKind::ChatClient, "too busy");
    let client = FakeClient::new([Reply::from(refused), say("good").into()]);
    let agent = with_history(&client);
    let session = Session::new();
    let error = in_time(agent.run("a").session(&session)).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClient);
    in_time(agent.run("a").session(&session)).await.unwrap();
    assert_eq!(texts(&client, 1), ["a"]);
}

#[tokio::test]
async fn a_dropped_stream_frees_the_session_and_ends_the_request() {
    let client = FakeClient::new([
        Reply::Silent(vec![update(vec![Content::text("half")])]),
        say("good").into(),
    ]);
    let agent = with_history(&client);
    let session = Session::new();
    let mut stream = agent.run("a").session(&session).stream();
    assert_eq!(
        in_time(stream.next()).await.unwrap().unwrap().text(),
        "half"
    );
    let busy = in_time(agent.run("b").session(&session)).await;
    assert!(busy.is_err(), "two runs at once have one session");
    drop(stream);
    assert_eq!(client.open_requests(), 0);
    in_time(agent.run("c").session(&session)).await.unwrap();
    assert_eq!(texts(&client, 1), ["c"]);
}

#[tokio::test]
async fn a_stop_ends_a_run_that_waits_for_the_model() {
    for is_streamed in [false, true] {
        let client = FakeClient::new([Reply::Silent(Vec::new())]);
        let agent = with_history(&client);
        let session = Session::new();
        let stop = StopToken::new();
        let run = agent.run("a").session(&session).stop(&stop);
        let work = async {
            if is_streamed {
                run.stream().finish().await
            } else {
                run.await
            }
        };
        let (end, ()) = in_time(async {
            tokio::join!(work, async {
                tokio::task::yield_now().await;
                stop.stop("test");
            })
        })
        .await;
        assert_eq!(end.unwrap_err().kind(), ErrorKind::Cancelled);
        assert_eq!(client.open_requests(), 0);
        assert!(session.begin_run().is_ok());
    }
}

#[tokio::test]
async fn a_stop_ends_a_middleware_that_waits() {
    let wait = from_fn(|_: &mut AgentContext, _| Box::pin(std::future::pending()));
    let mut middleware = MiddlewareSet::default();
    middleware.agent.push(Arc::new(wait));
    let agent = ChatAgent::builder(FakeClient::default());
    let agent = agent.middleware(middleware).build().unwrap();
    let stop = StopToken::new();
    stop.stop("test");
    let error = in_time(agent.run("a").stop(&stop)).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
}

#[tokio::test]
async fn a_middleware_can_try_a_refused_request_again() {
    for is_streamed in [false, true] {
        let refused = Error::new(ErrorKind::ChatClient, "too busy");
        let client = FakeClient::new([Reply::from(refused), say("good").into()]);
        let tries = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&tries);
        let retry = from_fn(move |context: &mut AgentContext, next| {
            let count = Arc::clone(&count);
            Box::pin(async move {
                while next.run(context).await.is_err() {
                    count.fetch_add(1, Ordering::SeqCst);
                }
                Ok(())
            })
        });
        let mut middleware = MiddlewareSet::default();
        middleware.agent.push(Arc::new(retry));
        let session = Session::new();
        let agent = with_history(&client);
        let run = agent.run("a").session(&session).middleware(middleware);
        let answer = if is_streamed {
            in_time(run.stream().finish()).await.unwrap()
        } else {
            in_time(run).await.unwrap()
        };
        assert_eq!(answer.text(), "good");
        assert_eq!((tries.load(Ordering::SeqCst), client.calls()), (1, 2));
    }
}

#[tokio::test]
async fn providers_work_around_a_run_and_a_run_without_a_session() {
    let log = Log::default();
    let client = FakeClient::new([say("ok")]);
    let agent = ChatAgent::builder(client.clone())
        .provider(Noting::new("p1", &log))
        .provider(Noting::new("p2", &log))
        .build()
        .unwrap();
    in_time(agent.run("a")).await.unwrap();
    let expected = [
        "p1 before, sees []",
        "p2 before, sees [p1]",
        "p2 after",
        "p1 after",
    ];
    assert_eq!(log.take(), expected);
    assert_eq!(texts(&client, 0), ["from p1", "from p2", "a"]);
}

#[tokio::test]
async fn a_tool_finds_the_agent_and_its_keys_but_never_a_claim_of_the_caller() {
    let who = Tool::with_schema(
        "who",
        "",
        json!({"type": "object", "properties": {}}),
        |_: serde_json::Value, context: ToolContext| async move {
            let name = context
                .values
                .get::<AgentInfo>()
                .and_then(|info| info.name.clone());
            let keys = context.values.get::<OwnKeys>().cloned().unwrap_or_default();
            format!("{name:?} {:?}", keys.session)
        },
    );
    let client = FakeClient::new([answer(vec![call("who")]), say("ok")]);
    let builder = ChatAgent::builder(client).name("parent").tools(who);
    let agent = builder.session_key("mine").build().unwrap();
    let run = agent.run("a").value(OwnKeys::new(["false"]));
    let result = in_time(run).await.unwrap();
    let results = agent_framework_testkit::results(&result.messages);
    assert_eq!(results[0].1, r#"Some("parent") {"mine"}"#);
}

#[tokio::test]
async fn an_agent_is_shared_between_tasks() {
    let agent = ChatAgent::builder(FakeClient::default()).build().unwrap();
    let runs = (0..20).map(|n| {
        let agent = agent.clone();
        tokio::spawn(async move { agent.run(format!("{n}")).await.unwrap().text() })
    });
    let answers = in_time(futures_util::future::join_all(runs)).await;
    for (n, answer) in answers.into_iter().enumerate() {
        assert_eq!(answer.unwrap(), format!("test response - {n}"));
    }
}

/// Remembers the whole list of messages before the loop starts, and can refuse it.
struct Ready {
    seen: Log,
    refuses: bool,
}

impl ContextProvider for Ready {
    fn id(&self) -> &'static str {
        "ready"
    }

    fn context_ready(&self, turn: &mut Turn, messages: &MessageList) -> Result<()> {
        let texts: Vec<String> = messages.visible().map(Message::text).collect();
        self.seen
            .add(format!("{} {}", texts.join(", "), turn.continues));
        if self.refuses {
            return Err(Error::new(ErrorKind::MiddlewareFailure, "not with this"));
        }
        Ok(())
    }
}

#[tokio::test]
async fn a_provider_sees_all_messages_before_the_loop_starts_and_can_refuse_them() {
    for refuses in [false, true] {
        let (log, seen) = (Log::default(), Log::default());
        let client = FakeClient::new([say("hi")]);
        let ready = Ready {
            seen: seen.clone(),
            refuses,
        };
        // The other provider comes later in the list, and its message is there already.
        let builder = ChatAgent::builder(client.clone()).provider(ready);
        let agent = builder.provider(Noting::new("late", &log)).build().unwrap();
        let end = in_time(agent.run("in").session(&Session::new())).await;
        assert_eq!(end.is_err(), refuses);
        assert_eq!(client.calls(), usize::from(!refuses));
        assert_eq!(seen.take(), ["from late, in false"]);
    }
}

#[tokio::test]
async fn a_provider_knows_that_the_service_has_more_messages() {
    let seen = Log::default();
    let ready = Ready {
        seen: seen.clone(),
        refuses: true,
    };
    let agent = ChatAgent::builder(FakeClient::new([say("hi")]));
    let agent = agent.provider(ready).build().unwrap();
    let session = Session::new();
    session.set_service_id(Some(json!("conversation-1")));
    in_time(agent.run("in").session(&session))
        .await
        .unwrap_err();
    assert_eq!(seen.take(), ["in true"]);
}

#[test]
fn a_host_can_ask_for_the_keys_that_belong_to_the_agent() {
    let builder = ChatAgent::builder(FakeClient::default());
    let agent = builder
        .provider(Noting::new("notes", &Log::default()))
        .provider(History::new(SessionHistory::new()))
        .build()
        .unwrap();
    assert_eq!(agent.provider_keys(), ["notes", "in_memory"]);
    assert_eq!(agent.history_keys(), ["in_memory"]);
}

#[tokio::test]
async fn delegated_run_cannot_consume_parent_recovery_messages() {
    use agent_framework_core::{keys, types::Message};
    let client = FakeClient::new([say("done")]);
    let tool = with_history(&client)
        .as_tool()
        .shares_session()
        .build()
        .unwrap();
    let outer = Session::new();
    let taken = json!([{"id":"late", "message":Message::user("parent only")}]);
    outer.set(keys::TAKEN_MESSAGES, taken.clone());
    let context = ToolContext {
        session: Some(outer.clone()),
        values: agent_framework_core::Values::new().with(OwnKeys::default()),
        ..ToolContext::default()
    };
    let task = json!({"task":"delegate"}).as_object().unwrap().clone();
    tool.invoke(task, context).await.unwrap();
    assert_eq!(texts(&client, 0), ["delegate"]);
    assert_eq!(
        outer.state().unwrap().get(keys::TAKEN_MESSAGES),
        Some(&taken)
    );
}

/// The rules of a program stand before the instructions of the agent. Alone they have no empty lines around them.
#[tokio::test]
async fn first_instructions_stand_before_the_ones_of_the_agent() {
    for (own, expected) in [
        (Some("Be short."), "Be kind.\n\nBe short."),
        (Some(""), "Be kind."),
        (None, "Be kind."),
    ] {
        let client = FakeClient::new([say("ok")]);
        let builder = ChatAgent::builder(client.clone());
        let builder = match own {
            Some(own) => builder.instructions(own),
            None => builder,
        };
        let agent = builder.instructions_first("Be kind.").build().unwrap();
        in_time(agent.run("Hi")).await.unwrap();
        let sent = client.requests()[0].options.instructions.clone();
        assert_eq!(sent, Some(expected.into()));
    }
}
