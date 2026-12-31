//! The observer sees each step, and it can stop the run.

use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_framework_core::transcript::MessageList;
use agent_framework_core::types::{Content, Error, ErrorKind, Message, Result};
use agent_framework_core::{
    BoxFuture, ChatClient, ChatContext, ChatRequest, ChatStream, ClientInfo, Compaction,
    CompactionStrategy, Middleware, MiddlewareFuture, MiddlewareSet, Next, RunEvent, RunObserver,
    Session, Verdict,
};
use agent_framework_testkit::{
    Events, FakeClient, ManualClock, Play, Reply, answer, failing_tool, options, partial, results,
    say, update,
};
use futures_util::FutureExt as _;

use super::{call, gives, with_conversation};

#[tokio::test]
async fn it_sees_each_step_in_order() {
    let client = FakeClient::new([
        answer(vec![call("1", "good"), call("2", "bad"), call("3", "gone")]),
        say("done"),
    ]);
    let events = Events::new();
    let tools = [gives("good", "ok"), failing_tool("bad", "no")];
    let play = Play::new(&client, options(&tools)).config(|config| config.is_parallel = false);
    let play = play.request(|request| request.observer = Some(Arc::new(events.clone())));
    play.whole().await.unwrap();
    let expected = [
        "model started: Turn",
        "model ended: 3 calls",
        "tool started: good",
        "tool ended: Completed",
        "tool started: bad",
        "tool ended: Failed",
        "tool started: gone",
        "tool ended: Refused",
        "model started: Turn",
        "model ended: 0 calls",
    ];
    assert_eq!(events.names(), expected);
}

#[tokio::test]
async fn it_hears_of_each_change_of_the_session() {
    let client = FakeClient::new([with_conversation(say("done"), "conversation")]);
    let events = Events::new();
    let play = Play::new(&client, options(&[])).session(&Session::new());
    let play = play.request(|request| request.observer = Some(Arc::new(events.clone())));
    play.whole().await.unwrap();
    assert_eq!(events.names().last().unwrap(), "session changed");
}

#[tokio::test]
async fn it_can_stop_the_run_before_a_tool_runs() {
    let client = FakeClient::new([
        answer(vec![call("1", "first"), call("2", "second")]),
        say("never"),
    ]);
    let events = Events::new().stop_when(|event| match event {
        RunEvent::ToolStarted { name, .. } if name == "second" => {
            Some(Error::new(ErrorKind::Tool, "too expensive"))
        }
        _ => None,
    });
    let (first, second) = (gives("first", "one"), gives("second", "two"));
    let tools = [first.clone(), second.clone()];
    let play = Play::new(&client, options(&tools)).config(|config| config.is_parallel = false);
    let play = play.request(|request| request.observer = Some(Arc::new(events.clone())));
    let error = play.whole().await.unwrap_err();
    assert!(error.to_string().contains("too expensive"));
    assert_eq!((first.call_count(), second.call_count()), (1, 0));
    assert_eq!(client.calls(), 1);
    let made = partial(&error);
    let results = results(&made.messages);
    assert_eq!(results.len(), 2, "each call has a result");
    assert_eq!(results[0], ("1", "one"));
}

/// Hides all messages besides the last one.
struct KeepLast;

impl CompactionStrategy for KeepLast {
    fn name(&self) -> &'static str {
        "keep last"
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        let count = messages.entries().len();
        for entry in messages.entries_mut().iter_mut().take(count - 1) {
            entry.marks.excluded = true;
        }
        Box::pin(std::future::ready(Ok(count > 1)))
    }
}

#[tokio::test]
async fn it_sees_what_compaction_saves() {
    let client = FakeClient::new([say("done")]);
    let events = Events::new();
    let play = Play::new(&client, options(&[]))
        .messages(vec![Message::user("a long old text"), Message::user("new")])
        .config(|config| config.compaction = Compaction::new(KeepLast))
        .request(|request| request.observer = Some(Arc::new(events.clone())));
    play.whole().await.unwrap();
    let expected = [
        "model started: Turn",
        "compaction started: keep last",
        "compaction ended: smaller",
        "model ended: 0 calls",
    ];
    assert_eq!(events.names(), expected);
}

/// Middleware that fails after the answer of the service. The program must know that the service has the messages.
struct FailsLate;

impl Middleware<ChatContext> for FailsLate {
    fn handle<'a>(
        &'a self,
        call: &'a mut ChatContext,
        next: Next<'a, ChatContext>,
    ) -> MiddlewareFuture<'a, ChatContext> {
        Box::pin(async move {
            next.run(call).await?;
            call.response().await?;
            Err(Error::new(ErrorKind::Middleware, "audit failed").into())
        })
    }
}

#[tokio::test]
async fn it_knows_if_the_service_gave_its_complete_answer() {
    let refused = || Reply::from(Error::new(ErrorKind::ChatClient, "too busy"));
    let good = || {
        let mut answer = say("done");
        answer.conversation_id = Some("S1".to_owned());
        Reply::from(answer)
    };
    let with_audit = || MiddlewareSet::new().with_chat(FailsLate);
    for (reply, middleware, expected) in [
        (good(), MiddlewareSet::new(), (true, Some("S1"))),
        (good(), with_audit(), (true, Some("S1"))),
        (refused(), MiddlewareSet::new(), (false, None)),
        (refused(), with_audit(), (false, None)),
    ] {
        let client = FakeClient::new([reply]);
        let events = Events::new();
        let play = Play::new(&client, options(&[])).request(|request| {
            request.observer = Some(Arc::new(events.clone()));
            request.middleware = middleware;
        });
        let _ = play.whole().await;
        let Some(RunEvent::ModelCallEnded {
            is_answered,
            conversation_id,
            ..
        }) = events.all().pop()
        else {
            panic!("the call has an end");
        };
        assert_eq!((is_answered, conversation_id.as_deref()), expected);
    }
}

/// The client learns of the observer from the values of the call.
#[tokio::test]
async fn it_hears_that_the_client_waits_and_how_many_times_it_asked() {
    let waits = Reply::decide(|request| {
        let observer = request.call.values.get::<Arc<dyn RunObserver>>().unwrap();
        for _ in 0..2 {
            let event = RunEvent::waiting(Instant::now());
            let verdict = observer.event(&event).now_or_never().unwrap();
            assert!(matches!(verdict, Verdict::Continue));
        }
        say("done")
    });
    let client = FakeClient::new([waits]);
    let events = Events::new();
    let play = Play::new(&client, options(&[]));
    let play = play.request(|request| request.observer = Some(Arc::new(events.clone())));
    play.whole().await.unwrap();
    assert_eq!(events.names()[1..3], ["waiting", "waiting"]);
    let Some(RunEvent::ModelCallEnded { attempts, .. }) = events.all().pop() else {
        panic!("the last event is the end of the call");
    };
    assert_eq!(attempts, 3);
}

/// Gives parts of an answer, and lets time pass before each.
struct Slow(ManualClock, ClientInfo);

impl ChatClient for Slow {
    fn info(&self) -> &ClientInfo {
        &self.1
    }

    fn respond(&self, _: ChatRequest) -> ChatStream {
        let clock = self.0.clone();
        ChatStream::generate(move |out| async move {
            for (wait, text) in [(2, ""), (1, "good "), (5, "morning"), (3, "!")] {
                clock.advance(Duration::from_secs(wait));
                out.send(update(vec![Content::text(text)])).await;
            }
            Err(Error::new(ErrorKind::ChatClient, "the line broke"))
        })
    }
}

#[tokio::test]
async fn it_learns_the_times_of_an_answer_and_a_broken_one_keeps_its_text() {
    let clock = ManualClock::new();
    let events = Events::new();
    let slow = Slow(clock.clone(), ClientInfo::default());
    let play = Play::with_client(slow, options(&[]))
        .config(|config| config.clock = Arc::new(clock))
        .request(|request| request.observer = Some(Arc::new(events.clone())));
    let error = play.stream().await.end.unwrap_err();
    assert_eq!(partial(&error).open_text.unwrap(), "good morning!");
    let Some(RunEvent::ModelCallEnded {
        first_output,
        first_text,
        longest_silence,
        ..
    }) = events.all().pop()
    else {
        panic!("the last event is the end of the call");
    };
    let seconds = |time: Option<Duration>| time.unwrap().as_secs();
    assert_eq!(
        [first_output, first_text, longest_silence].map(seconds),
        [2, 3, 5]
    );
}

#[tokio::test]
async fn a_failure_after_an_accepted_request_sends_no_result_twice() {
    let client = FakeClient::new([
        with_conversation(answer(vec![call("1", "work")]), "first"),
        with_conversation(say("done"), "accepted"),
    ]);
    let observer = Events::new().stop_when(|event| {
        matches!(event, RunEvent::ModelCallEnded { index: 2, .. })
            .then(|| Error::other("observer failed"))
    });
    let session = Session::new();
    let error = Play::new(&client, options(&[gives("work", "ok")]))
        .session(&session)
        .request(|request| request.observer = Some(Arc::new(observer)))
        .whole()
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "observer failed");
    assert_eq!(
        results(client.requests()[1].messages.visible()),
        [("1", "ok")]
    );
    let sent = client.requests();
    let submissions = sent
        .iter()
        .flat_map(|request| results(request.messages.visible()))
        .collect::<Vec<_>>();
    assert_eq!(submissions, [("1", "ok")]);
    assert_eq!(session.service_id(), Some(serde_json::json!("accepted")));
}

#[tokio::test]
async fn a_stop_at_the_save_of_an_answer_leaves_a_result_for_its_calls() {
    let client = FakeClient::new([with_conversation(answer(vec![call("1", "work")]), "first")]);
    let observer = Events::new()
        .stop_when(|event| matches!(event, RunEvent::SessionChanged).then(|| Error::other("stop")));
    let session = Session::new();
    let work = gives("work", "ok");
    let error = Play::new(&client, options(std::slice::from_ref(&work)))
        .session(&session)
        .request(|request| request.observer = Some(Arc::new(observer)))
        .whole()
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "stop");
    assert_eq!(session.service_id(), Some(serde_json::json!("first")));
    assert_eq!(work.call_count(), 0);
    let agent = agent_framework_testkit::TestAgent::new(&client, &[work]);
    let restored = agent_framework_testkit::reloaded(&session);
    agent.run(&restored, ["next"], false).await.end.unwrap();
    let sent = client.requests();
    assert_eq!(sent[1].options.conversation_id.as_deref(), Some("first"));
    let answers = results(sent[1].messages.visible());
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0].0, "1");
}

#[tokio::test]
async fn a_tool_start_that_the_observer_stopped_has_an_end() {
    let client = FakeClient::new([answer(vec![call("1", "work")])]);
    let observer = Events::new().stop_when(|event| {
        matches!(event, RunEvent::ToolStarted { .. }).then(|| Error::other("stop"))
    });
    let work = gives("work", "ok");
    let error = Play::new(&client, options(std::slice::from_ref(&work)))
        .request(|request| request.observer = Some(Arc::new(observer.clone())))
        .whole()
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "stop");
    assert_eq!(work.call_count(), 0);
    let events = observer.all();
    let ends = events
        .iter()
        .filter(|event| matches!(event, RunEvent::ToolEnded { .. }));
    assert_eq!(ends.count(), 1);
}
