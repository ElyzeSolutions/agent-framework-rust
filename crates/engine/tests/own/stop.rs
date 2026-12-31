//! A stop ends a run in order. A drop ends it without a word.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_core::types::{Content, Error, ErrorKind, JsonMap, UsageDetails};
use agent_framework_core::{Delivery, Session, StopReason, StopToken, Tool, ToolError};
use agent_framework_testkit::{
    FakeClient, Play, Reply, answer, in_time, options, partial, results, say, update,
};
use futures_util::StreamExt as _;
use serde_json::json;
use tokio::sync::Notify;

use super::{call, endless, gives, with_conversation};

/// Remembers that it was dropped.
struct Flag(Arc<AtomicBool>);

impl Drop for Flag {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

#[tokio::test]
async fn a_stop_keeps_finished_results_and_says_what_is_not_known() {
    let (work, started) = endless("work");
    let client = FakeClient::new([with_conversation(
        answer(vec![
            call("1", "good"),
            call("2", "work"),
            call("3", "later"),
        ]),
        "conversation",
    )]);
    let later = gives("later", "never").exclusive();
    let stop = StopToken::new();
    let token = stop.clone();
    let play = Play::new(
        &client,
        options(&[gives("good", "ok"), work, later.clone()]),
    );
    let play = play.request(|request| request.stop = token);
    let (end, ()) = tokio::join!(play.whole(), async {
        started.notified().await;
        stop.stop("the person left");
    });
    let error = end.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    let reason = error.detail::<StopReason>().unwrap();
    assert_eq!(reason.as_str(), "the person left");
    assert_eq!(later.call_count(), 0);
    let made = partial(&error);
    let results = results(&made.messages);
    assert_eq!(results.len(), 3);
    assert_eq!(results[0], ("1", "ok"));
    assert!(results[1].1.contains("not known whether"));
    assert!(results[2].1.contains("did not run"));
    assert_eq!(client.calls(), 1, "a stop sends nothing");
}

#[tokio::test]
async fn a_stop_ends_a_silent_model_call() {
    let client = FakeClient::new([Reply::Silent(vec![update(vec![Content::text("so")])])]);
    let stop = StopToken::new();
    let token = stop.clone();
    let play = Play::new(&client, options(&[])).request(|request| request.stop = token);
    let mut stream = play.open(Delivery::Streamed).unwrap();
    assert_eq!(stream.next().await.unwrap().unwrap().text(), "so");
    stop.stop("enough");
    let error = in_time(stream.finish()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    assert_eq!(client.open_requests(), 0);
}

#[tokio::test]
async fn a_closed_stream_does_not_stop_the_token_of_the_caller() {
    let client = FakeClient::new([say("done")]);
    let stop = StopToken::new();
    let token = stop.clone();
    let play = Play::new(&client, options(&[])).request(|request| request.stop = token);
    let mut stream = play.open(Delivery::Streamed).unwrap();
    stream.next().await.unwrap().unwrap();
    in_time(stream.close()).await.unwrap();
    assert!(!stop.is_stopped());
}

#[tokio::test]
async fn a_drop_ends_a_tool_at_its_next_await_point() {
    let is_dropped = Arc::new(AtomicBool::new(false));
    let started = Arc::new(Notify::new());
    let (flag, signal) = (Arc::clone(&is_dropped), Arc::clone(&started));
    let schema = json!({"type": "object"});
    let work = Tool::with_schema("work", "", schema, move |_: JsonMap, _| {
        let flag = Flag(Arc::clone(&flag));
        let signal = Arc::clone(&signal);
        async move {
            let _flag = flag;
            signal.notify_one();
            std::future::pending::<String>().await
        }
    });
    let client = FakeClient::new([answer(vec![call("1", "work")])]);
    let mut stream = Play::new(&client, options(&[work]))
        .open(Delivery::Streamed)
        .unwrap();
    let read = async { while stream.next().await.is_some() {} };
    tokio::select! {
        () = read => {}
        () = started.notified() => {}
    }
    assert!(!is_dropped.load(Ordering::SeqCst));
    drop(stream);
    let ends = async {
        while !is_dropped.load(Ordering::SeqCst) {
            tokio::task::yield_now().await;
        }
    };
    in_time(ends).await;
    assert_eq!(client.calls(), 1);
}

#[tokio::test]
async fn a_drop_during_a_settlement_shows_no_consent() {
    let schema = json!({"type": "object"});
    let consent = Tool::with_schema("consent", "", schema, async |_: JsonMap, _| {
        let link = Content::consent_request("https://consent.example.com");
        Err::<String, _>(ToolError::NeedsInput(vec![link]))
    });
    let calls = with_conversation(answer(vec![call("1", "consent")]), "resp_calls");
    let client = FakeClient::new([calls]).then(Reply::Silent(Vec::new()));
    let session = Session::new();
    let play = Play::new(&client, options(&[consent])).session(&session);
    let mut stream = play.open(Delivery::Streamed).unwrap();
    let mut kinds = Vec::new();
    let read = async {
        while let Some(update) = stream.next().await {
            let contents = update.unwrap().contents;
            kinds.extend(contents.iter().map(|c| c.type_name().to_owned()));
        }
    };
    let settles = async {
        while client.calls() < 2 {
            tokio::task::yield_now().await;
        }
    };
    tokio::select! {
        () = read => {}
        () = in_time(settles) => {}
    }
    assert_eq!(client.open_requests(), 1);
    drop(stream);
    assert_eq!(client.open_requests(), 0);
    assert_eq!(kinds, ["function_call"]);
    assert_eq!(session.service_id(), Some(json!("resp_calls")));
}

#[tokio::test]
async fn an_error_has_what_the_run_had_made() {
    let mut first = answer(vec![call("1", "work")]);
    first.usage_details = Some(UsageDetails::new().with(UsageDetails::INPUT, 7));
    let client = FakeClient::new([first]).then(Error::new(ErrorKind::ChatClient, "down"));
    let play = Play::new(&client, options(&[gives("work", "ok")]));
    let error = play.whole().await.unwrap_err();
    let made = partial(&error);
    assert_eq!(results(&made.messages), [("1", "ok")]);
    assert_eq!(made.model_calls, 2);
    assert_eq!(made.usage.unwrap().get(UsageDetails::INPUT), Some(7));
}
