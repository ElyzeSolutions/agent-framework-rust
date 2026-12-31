//! The way of a request: the middleware from the outside to the inside, compaction, and the client.

use std::sync::{Arc, Mutex};

use agent_framework_core::transcript::MessageList;
use agent_framework_core::types::{Content, Error, ErrorKind, Message, Result};
use agent_framework_core::{
    BoxFuture, ChatContext, Compaction, CompactionStrategy, Delivery, Halt, Middleware,
    MiddlewareSet, Session, StopToken, from_fn,
};
use agent_framework_testkit::{
    FakeClient, Play, Reply, answer, in_time, options, results, say, update,
};
use futures_util::StreamExt as _;
use serde_json::json;
use tokio::sync::Notify;

use super::{call, gives, with_conversation};

type Log = Arc<Mutex<Vec<String>>>;

/// Tries a request again after a refusal, up to three times in total.
fn retry() -> impl Middleware<ChatContext> {
    from_fn(|context: &mut ChatContext, next| {
        Box::pin(async move {
            for _ in 0..2 {
                match next.run(context).await {
                    Err(Halt::Fail(error)) if error.kind() == ErrorKind::ChatClient => {}
                    end => return end,
                }
            }
            next.run(context).await
        })
    })
}

fn refused() -> Error {
    Error::new(ErrorKind::ChatClient, "too many requests")
}

#[tokio::test]
async fn a_middleware_can_try_a_refused_request_again() {
    for is_streamed in [false, true] {
        let work = gives("work", "ok");
        let client = FakeClient::new([answer(vec![call("1", "work")])])
            .then(refused())
            .then(refused())
            .then(say("done"));
        let play = Play::new(&client, options(std::slice::from_ref(&work)));
        let play = play.middleware(MiddlewareSet::new().with_chat(retry()));
        let played = play.run(is_streamed).await;
        assert_eq!(played.response().messages.last().unwrap().text(), "done");
        assert_eq!(results(&played.response().messages), [("1", "ok")]);
        assert_eq!((client.calls(), work.call_count()), (4, 1));
    }
}

/// The reader has a part of the answer, so another try would show it two times.
#[tokio::test]
async fn an_answer_that_breaks_after_its_first_part_is_not_tried_again() {
    let broken = Reply::Broken(vec![update(vec![Content::text("so")])], refused());
    let client = FakeClient::new([broken]).then(say("never"));
    let play = Play::new(&client, options(&[]));
    let play = play.middleware(MiddlewareSet::new().with_chat(retry()));
    let played = play.stream().await;
    assert!(played.end.is_err());
    assert_eq!((client.calls(), played.updates.len()), (1, 1));
}

#[tokio::test]
async fn a_stop_ends_the_wait_of_a_middleware() {
    let waits = Arc::new(Notify::new());
    let signal = Arc::clone(&waits);
    let slow = from_fn(move |_: &mut ChatContext, _| {
        signal.notify_one();
        Box::pin(std::future::pending())
    });
    let client = FakeClient::new([say("never")]);
    let stop = StopToken::new();
    let token = stop.clone();
    let play = Play::new(&client, options(&[])).middleware(MiddlewareSet::new().with_chat(slow));
    let play = play.request(|request| request.stop = token);
    let (end, ()) = tokio::join!(play.whole(), async {
        waits.notified().await;
        stop.stop("enough");
    });
    assert_eq!(end.unwrap_err().kind(), ErrorKind::Cancelled);
    assert_eq!(client.calls(), 0);
}

#[tokio::test]
async fn a_stop_ends_a_request_that_has_no_answer_yet() {
    let client = FakeClient::new([Reply::Silent(Vec::new())]);
    let stop = StopToken::new();
    let token = stop.clone();
    let play = Play::new(&client, options(&[])).request(|request| request.stop = token);
    let (end, ()) = tokio::join!(play.whole(), async {
        while client.open_requests() == 0 {
            tokio::task::yield_now().await;
        }
        stop.stop("enough");
    });
    assert_eq!(end.unwrap_err().kind(), ErrorKind::Cancelled);
    assert_eq!(client.open_requests(), 0);
}

fn layer(name: &'static str, log: &Log) -> impl Middleware<ChatContext> + use<> {
    let log = Arc::clone(log);
    from_fn(move |context: &mut ChatContext, next| {
        let log = Arc::clone(&log);
        Box::pin(async move {
            log.lock().unwrap().push(format!("{name} before"));
            context.request.messages.push(Message::user(name));
            next.run(context).await?;
            log.lock().unwrap().push(format!("{name} after"));
            Ok(())
        })
    })
}

struct Look(Log);

impl CompactionStrategy for Look {
    fn name(&self) -> &'static str {
        "look"
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        let texts: Vec<String> = messages.visible().map(Message::text).collect();
        let line = format!("compaction of {}", texts.join(", "));
        self.0.lock().unwrap().push(line);
        Box::pin(std::future::ready(Ok(false)))
    }
}

/// This list is a contract: middleware of the settings, middleware of the request, compaction, client.
#[tokio::test]
async fn the_layers_have_a_fixed_order() {
    let log: Log = Arc::default();
    let at_client = Arc::clone(&log);
    let client = FakeClient::new([Reply::decide(move |_| {
        at_client.lock().unwrap().push("client".to_owned());
        say("done")
    })]);
    let play = Play::new(&client, options(&[]))
        .config(|config| {
            config.middleware = MiddlewareSet::new().with_chat(layer("settings", &log));
            config.compaction = Compaction::new(Look(Arc::clone(&log)));
        })
        .middleware(
            MiddlewareSet::new()
                .with_chat(layer("first", &log))
                .with_chat(layer("second", &log)),
        );
    let response = play.whole().await.unwrap().response;
    let expected = [
        "settings before",
        "first before",
        "second before",
        "compaction of hello, settings, first, second",
        "client",
        "second after",
        "first after",
        "settings after",
    ];
    assert_eq!(*log.lock().unwrap(), expected);
    assert_eq!(
        response.messages.len(),
        1,
        "a middleware changes one request, not the run"
    );
}

#[tokio::test]
async fn the_conversation_of_a_broken_answer_is_not_kept() {
    for is_dropped in [false, true] {
        let mut first = update(vec![Content::text("so")]);
        first.conversation_id = Some("broken".to_owned());
        let reply = if is_dropped {
            Reply::Silent(vec![first])
        } else {
            Reply::Broken(vec![first], refused())
        };
        let client = FakeClient::new([reply]);
        let session = Session::new();
        session.set_service_id(Some(json!("before")));
        let play = Play::new(&client, options(&[])).session(&session);
        let mut stream = play.open(Delivery::Streamed).unwrap();
        stream.next().await.unwrap().unwrap();
        if is_dropped {
            drop(stream);
        } else {
            in_time(stream.finish()).await.unwrap_err();
        }
        assert_eq!(session.service_id(), Some(json!("before")));
    }
}

/// The next run must continue the conversation of the service, also when a program runs the calls itself.
#[tokio::test]
async fn the_session_follows_the_service_without_the_loop() {
    for is_streamed in [false, true] {
        let session = Session::new();
        session.set_service_id(Some("resp_1".into()));
        let client = FakeClient::new([with_conversation(say("hi"), "resp_2"), say("bye")]);
        for _ in 0..2 {
            let play = Play::new(&client, options(&[])).session(&session);
            let play = play.config(|config| config.is_enabled = false);
            play.run(is_streamed).await.end.unwrap();
            // An answer that names no conversation changes nothing.
            assert_eq!(session.service_id(), Some(json!("resp_2")));
        }
    }
}
