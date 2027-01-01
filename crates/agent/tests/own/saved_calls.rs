//! What is saved after each model call, after a failure and behind a gate.

use std::sync::{Arc, Mutex};

use agent_framework_agent::{ChatAgent, ChatAgentBuilder, SessionHistory};
use agent_framework_compaction::{CompactionProvider, SlidingWindowStrategy};
use agent_framework_core::types::{Content, Error, ErrorKind, FunctionCall, Message, Result};
use agent_framework_core::{
    AgentContext, AgentExt, BoxFuture, ChatOptions, Compaction, History, HistoryStore, Middleware,
    MiddlewareSet, RunEvent, RunObserver, Session, SkipHistories, Tool, ToolContext, Verdict,
    from_fn,
};
use agent_framework_engine::{SaveGate, enqueue_messages, pending_messages};
use agent_framework_testkit::{
    FakeClient, Reply, answer, broken_pair, describe, in_time, recorded, reloaded, say, tool,
};
use serde_json::json;

use crate::support::{Log, history};

fn call() -> Content {
    FunctionCall::new("c1", "work", "{}").into()
}

/// A tool that says when it runs.
fn work(log: &Log) -> Tool {
    let log = log.clone();
    tool("work", &[], move |_| {
        log.add("tool".to_owned());
        "worked".to_owned()
    })
}

fn texts(client: &FakeClient, request: usize) -> Vec<String> {
    describe(client.requests()[request].messages.visible())
}

fn in_session(client: &FakeClient, log: &Log) -> ChatAgentBuilder {
    let builder = ChatAgent::builder(client.clone()).tools(work(log));
    builder.provider(History::new(SessionHistory::new()))
}

#[tokio::test]
async fn each_call_is_saved_before_its_tools_start() {
    for is_streamed in [false, true] {
        let log = Log::default();
        let mut replies = [answer(vec![call()]), say("done")];
        for reply in &mut replies {
            reply.response_id = Some("r1".to_owned());
        }
        let agent = ChatAgent::builder(FakeClient::new(replies)).tools(work(&log));
        let agent = agent.provider(history("h", &log)).save_each_call(true);
        let run = agent.build().unwrap();
        let session = Session::new();
        let run = run.run("a").session(&session);
        let answer = if is_streamed {
            let mut stream = run.stream();
            while let Some(update) = in_time(stream.next()).await {
                // A next run must not go on from the middle of this one.
                assert_eq!(update.unwrap().response_id, None);
            }
            stream.finish().await.unwrap()
        } else {
            in_time(run).await.unwrap()
        };
        assert_eq!((answer.response_id, answer.messages.len()), (None, 3));
        let expected = [
            "h loads",
            "h saves a, ",
            "tool",
            "h loads",
            "h saves , done",
        ];
        assert_eq!(log.take(), expected);
        assert_eq!(session.service_id(), None);
    }
}

#[tokio::test]
async fn saves_of_each_call_do_not_fit_to_a_conversation_of_the_service() {
    let log = Log::default();
    let client = FakeClient::default();
    let agent = in_session(&client, &log).save_each_call(true);
    let agent = agent.build().unwrap();
    let options = ChatOptions {
        conversation_id: Some("conv_1".to_owned()),
        ..ChatOptions::default()
    };
    let error = in_time(agent.run("a").options(options)).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AgentInvalidRequest);
    assert_eq!(client.calls(), 0);
}

/// The model fails after a tool ran. The same request again does not run the tool a second time, and the model sees each message once.
#[tokio::test]
async fn a_second_try_keeps_the_finished_work() {
    for saves_each_call in [false, true] {
        let log = Log::default();
        let broken = Error::new(ErrorKind::ChatClient, "too busy");
        let client = FakeClient::new([
            answer(vec![call()]).into(),
            Reply::from(broken),
            say("done").into(),
            say("next").into(),
        ]);
        let agent = in_session(&client, &log).save_each_call(saves_each_call);
        let agent = agent.build().unwrap();
        let session = Session::new();
        in_time(agent.run("a").session(&session)).await.unwrap_err();
        assert_ne!(recorded(&session), []);
        let answer = in_time(agent.run("a").session(&session)).await.unwrap();
        assert_eq!(answer.text(), "done");
        assert_eq!(log.take(), ["tool"]);
        let so_far = [
            "user:text:a",
            "assistant:function_call:c1",
            "tool:function_result:c1",
        ];
        assert_eq!(texts(&client, 2), so_far);
        assert_eq!(recorded(&session), [], "the history has it now");
        in_time(agent.run("b").session(&session)).await.unwrap();
        let mut expected = so_far.to_vec();
        expected.extend(["assistant:text:done", "user:text:b"]);
        assert_eq!(texts(&client, 3), expected);
    }
}

/// A store that gives an id to each message.
struct WithIds(SessionHistory);

impl HistoryStore for WithIds {
    fn id(&self) -> &str {
        self.0.id()
    }

    fn load<'a>(&'a self, session: &'a Session) -> BoxFuture<'a, Result<Vec<Message>>> {
        Box::pin(async move {
            let mut messages = self.0.load(session).await?;
            for (number, message) in messages.iter_mut().enumerate() {
                message.message_id = Some(format!("m{number}"));
            }
            Ok(messages)
        })
    }

    fn save<'a>(&'a self, session: &'a Session, new: &'a [Message]) -> BoxFuture<'a, Result<()>> {
        self.0.save(session, new)
    }
}

/// The ids of a store do not hide that it has the messages which the failed run left.
#[tokio::test]
async fn a_store_with_own_ids_does_not_get_a_message_twice() {
    let client = FakeClient::new([
        answer(vec![call()]).into(),
        Reply::from(Error::new(ErrorKind::ChatClient, "too busy")),
        say("done").into(),
    ]);
    let agent = ChatAgent::builder(client.clone()).tools(work(&Log::default()));
    let agent = agent.provider(History::new(WithIds(SessionHistory::new())));
    let agent = agent.save_each_call(true).build().unwrap();
    let session = Session::new();
    in_time(agent.run("a").session(&session)).await.unwrap_err();
    in_time(agent.run("b").session(&session)).await.unwrap();
    let expected = [
        "user:text:a",
        "assistant:function_call:c1",
        "tool:function_result:c1",
        "user:text:b",
    ];
    assert_eq!(texts(&client, 2), expected);
}

/// Checks the answer of a run, and lets only a good one be saved.
fn guard(is_allowed: bool) -> impl Middleware<AgentContext> {
    from_fn(move |context: &mut AgentContext, next| {
        Box::pin(async move {
            let gate = SaveGate::new();
            let mut held = gate.hold()?;
            context.request.values.typed_mut().insert(gate);
            next.run(context).await?;
            if let Some(reply) = context.reply.take() {
                let answer = reply.finish().await?;
                context.reply = Some(agent_framework_core::AgentStream::from_response(answer));
            }
            if is_allowed {
                held.release().await?;
            }
            Ok(())
        })
    })
}

#[tokio::test]
async fn a_middleware_decides_whether_an_answer_is_saved() {
    for saves_each_call in [false, true] {
        for is_allowed in [false, true] {
            let log = Log::default();
            let client = FakeClient::new([answer(vec![call()]), say("done")]);
            let has_gate = Arc::new(Mutex::new(None));
            let seen = Arc::clone(&has_gate);
            let schema = json!({"type": "object", "properties": {}});
            let look = Tool::with_schema(
                "work",
                "",
                schema,
                move |_: serde_json::Value, context: ToolContext| {
                    *seen.lock().unwrap() = Some(context.values.get::<SaveGate>().is_some());
                    std::future::ready("worked")
                },
            );
            let middleware = MiddlewareSet::new().with_agent(guard(is_allowed));
            let agent = ChatAgent::builder(client.clone()).tools(look);
            let agent = agent.provider(history("h", &log)).middleware(middleware);
            let agent = agent.save_each_call(saves_each_call).build().unwrap();
            let session = Session::new();
            in_time(agent.run("a").session(&session)).await.unwrap();
            assert_eq!(*has_gate.lock().unwrap(), Some(false));
            let mut saves = log.take();
            saves.retain(|line| line.contains("saves"));
            let expected: &[&str] = match (is_allowed, saves_each_call) {
                (false, _) => &[],
                (true, false) => &["h saves a, , , done"],
                (true, true) => &["h saves a, ", "h saves , done"],
            };
            assert_eq!(saves, expected);
            // The model knew its own call, also while the save waited.
            assert!(texts(&client, 1).contains(&"assistant:function_call:c1".to_owned()));
        }
    }
}

#[tokio::test]
async fn a_message_in_the_session_goes_to_the_next_model_call() {
    let log = Log::default();
    let client = FakeClient::new([answer(vec![call()]), say("done")]);
    let session = Session::new();
    let inbox = session.clone();
    let write = tool("work", &[], move |_| {
        enqueue_messages(&inbox, Message::user("and be quick")).unwrap();
        "worked".to_owned()
    });
    let agent = ChatAgent::builder(client.clone()).tools(write);
    let agent = agent.provider(history("h", &log)).build().unwrap();
    let answer = in_time(agent.run("a").session(&session)).await.unwrap();
    let last = texts(&client, 1).pop();
    assert_eq!(last.as_deref(), Some("user:text:and be quick"));
    let from_person = answer
        .messages
        .iter()
        .find(|one| one.text() == "and be quick");
    assert_eq!(from_person.unwrap().author_name, None);
    assert_eq!(pending_messages(&session).unwrap(), []);
}

/// Copies the session each time the run says that it changed.
#[derive(Default)]
struct Copies(Mutex<Vec<Session>>, Session);

impl RunObserver for Copies {
    fn event<'a>(&'a self, event: &'a RunEvent) -> BoxFuture<'a, Verdict> {
        if matches!(event, RunEvent::SessionChanged) {
            self.0.lock().unwrap().push(reloaded(&self.1));
        }
        Box::pin(std::future::ready(Verdict::Continue))
    }
}

/// A program saves the session when the run says so, and then it dies. A saved call without a result must be an open call: else the next
/// request has a call without a result, and services refuse it.
#[tokio::test]
async fn a_session_that_is_saved_between_two_calls_can_go_on() {
    let log = Log::default();
    let client = FakeClient::new([answer(vec![call()]), say("done")]);
    let agent = in_session(&client, &log).save_each_call(true);
    let agent = agent.build().unwrap();
    let session = Session::new();
    let copies = Arc::new(Copies(Mutex::default(), session.clone()));
    let run = agent.run("a").session(&session);
    let run = run.observer(Arc::<Copies>::clone(&copies));
    assert_eq!(in_time(run).await.unwrap().text(), "done");
    let copies = copies.0.lock().unwrap().clone();
    assert!(copies.len() >= 2, "{}", copies.len());
    for copy in copies {
        let client = FakeClient::new([say("again")]);
        let agent = in_session(&client, &log).save_each_call(true);
        let agent = agent.build().unwrap();
        in_time(agent.run("a").session(&copy)).await.unwrap();
        let sent = client.requests().pop().unwrap();
        assert_eq!(broken_pair(sent.messages.visible()), None);
    }
}

/// Compaction makes ids up for messages that have none. A call that waits for a person is in the history and not in the request, so the
/// new question can get the made-up id of the call. The history must not take the question for a known message.
#[tokio::test]
async fn a_made_up_id_hides_no_question() {
    for saves_each_call in [false, true] {
        let session = Session::new();
        let window = || SlidingWindowStrategy::new(10).unwrap();
        let waits = FunctionCall::new("c1", "ask", "{}");
        for (question, reply) in [
            ("first", answer(vec![waits.into()])),
            ("second", say("the answer")),
        ] {
            let agent = ChatAgent::builder(FakeClient::new([reply]))
                .provider(History::new(SessionHistory::new()))
                .provider(CompactionProvider::new().with_after(Arc::new(window())))
                .compaction(Compaction::new(window()))
                .tools(tool("ask", &[], |_| "asked".to_owned()).needs_approval())
                .save_each_call(saves_each_call);
            let agent = agent.build().unwrap();
            let run = agent.run(question).session(&session);
            in_time(run).await.unwrap();
        }
        let saved = SessionHistory::new().load(&session).await.unwrap();
        let mut saved = describe(&saved);
        saved.retain(|line| !line.contains("approval_request"));
        let expected = [
            "user:text:first",
            "assistant:function_call:c1",
            "user:text:second",
            "assistant:text:the answer",
        ];
        assert_eq!(saved, expected, "each call: {saves_each_call}");
    }
}

/// A store for an audit: it is written, and the model never reads it.
struct Audit(Arc<Mutex<Vec<Message>>>);

impl HistoryStore for Audit {
    fn id(&self) -> &'static str {
        "audit"
    }

    fn load<'a>(&'a self, _: &'a Session) -> BoxFuture<'a, Result<Vec<Message>>> {
        Box::pin(async { Err(Error::new(ErrorKind::Storage, "nobody reads the audit")) })
    }

    fn save<'a>(&'a self, _: &'a Session, messages: &'a [Message]) -> BoxFuture<'a, Result<()>> {
        self.0.lock().unwrap().extend_from_slice(messages);
        Box::pin(std::future::ready(Ok(())))
    }
}

/// When no history gives the earlier calls back, the run itself must know them: with an audit alone and no session, and when the caller
/// has the conversation.
#[tokio::test]
async fn a_run_with_only_an_audit_knows_its_own_calls() {
    for skips in [false, true] {
        let client = FakeClient::new([answer(vec![call()]), say("done"), say("next")]);
        let saved = Arc::new(Mutex::new(Vec::new()));
        let mut agent = ChatAgent::builder(client.clone())
            .tools(work(&Log::default()))
            .provider(History::new(Audit(Arc::clone(&saved))).write_only())
            .save_each_call(true);
        let session = Session::new();
        if skips {
            agent = agent.provider(History::new(SessionHistory::new()));
            session.set("in_memory", json!({"messages": [Message::user("old")]}));
        }
        let agent = agent.build().unwrap();
        let mut run = agent.run("a");
        if skips {
            run = run.session(&session).value(SkipHistories);
        }
        assert_eq!(in_time(run).await.unwrap().text(), "done");
        let expected = [
            "user:text:a",
            "assistant:function_call:c1",
            "tool:function_result:c1",
        ];
        assert_eq!(texts(&client, 0), expected[..1]);
        assert_eq!(texts(&client, 1), expected, "{skips}");
        let mut all = expected.to_vec();
        all.push("assistant:text:done");
        assert_eq!(describe(&*saved.lock().unwrap()), all);
        // The next run knows nothing of this one.
        in_time(agent.run("b")).await.unwrap();
        assert_eq!(texts(&client, 2).last().unwrap(), "user:text:b");
        assert!(!texts(&client, 2).contains(&"user:text:a".to_owned()));
    }
}
