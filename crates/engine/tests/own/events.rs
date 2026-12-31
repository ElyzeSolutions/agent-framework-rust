//! The observer sees each step, and it can stop the run.

use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_framework_core::transcript::MessageList;
use agent_framework_core::types::{Content, Error, ErrorKind, Message, Result};
use agent_framework_core::{
    BoxFuture, ChatClient, ChatRequest, ChatStream, ClientInfo, Compaction, CompactionStrategy,
    RunEvent, RunObserver, Session, Verdict,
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
