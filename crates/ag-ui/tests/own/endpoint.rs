//! What an endpoint does with wrong requests and with readers that do not read.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use agent_framework_ag_ui::{Endpoint, EndpointBuilder, Event};
use agent_framework_core::Emitter;
use bytes::Bytes;
use futures_util::StreamExt as _;
use http::{Request, StatusCode};
use tokio::sync::Semaphore;

use crate::support::*;

fn build(source: Playing, change: impl FnOnce(EndpointBuilder) -> EndpointBuilder) -> Endpoint {
    let endpoint = change(open_to(source, SCOPE).keepalive(None));
    endpoint.build().unwrap()
}

/// Ends each run at once.
fn quick() -> Playing {
    Playing::new(|_, out| async move {
        begin(&out).await;
        finish(&out).await;
        Ok(())
    })
}

async fn begin(out: &Emitter<Event>) {
    let start = json!({"type": "RUN_STARTED", "threadId": "thread", "runId": "run"});
    out.send(event(&start)).await;
}

async fn finish(out: &Emitter<Event>) {
    let end = json!({"type": "RUN_FINISHED", "threadId": "thread", "runId": "run"});
    out.send(event(&end)).await;
}

fn hello() -> Value {
    user_in("thread", "Hello")
}

#[tokio::test]
async fn a_body_has_a_longest_length() {
    let body = hello().to_string();
    let endpoint = build(quick(), |it| it.max_body(body.len()));
    let answered = send_raw(&endpoint, request(body.clone())).await;
    assert_eq!(answered.status, StatusCode::OK);
    let answered = send_raw(&endpoint, request(body + " ")).await;
    assert_eq!(answered.status, StatusCode::PAYLOAD_TOO_LARGE);
}

/// A page of another website can send these without a question of the browser.
#[tokio::test]
async fn only_json_is_a_request() {
    let endpoint = build(quick(), |it| it);
    for kind in [
        None,
        Some("text/plain"),
        Some("application/x-www-form-urlencoded"),
        Some("text/plain; application/json"),
    ] {
        let mut request = Request::post("/");
        if let Some(kind) = kind {
            request = request.header("content-type", kind);
        }
        let request = request.body(Bytes::from(hello().to_string())).unwrap();
        let answered = send_raw(&endpoint, request).await;
        assert_eq!(answered.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
}

#[tokio::test]
async fn very_deep_json_is_refused() {
    let endpoint = build(quick(), |it| it);
    let deep = "[".repeat(100_000);
    for body in [deep.clone(), format!("{{\"messages\":[],\"state\":{deep}")] {
        let answered = send_raw(&endpoint, request(body)).await;
        assert_eq!(answered.status, StatusCode::UNPROCESSABLE_ENTITY);
    }
}

/// A run that sends 100 events after its start, and counts them.
fn long(sent: &Arc<AtomicUsize>) -> Playing {
    let sent = Arc::clone(sent);
    Playing::new(move |_, out| {
        let sent = Arc::clone(&sent);
        async move {
            begin(&out).await;
            for index in 0..100 {
                let note = json!({"type": "CUSTOM", "name": "note", "value": index});
                out.send(event(&note)).await;
                sent.fetch_add(1, Ordering::SeqCst);
            }
            finish(&out).await;
            Ok(())
        }
    })
}

/// The connection of such a reader can look good for hours.
#[tokio::test(start_paused = true)]
async fn a_reader_that_stops_does_not_hold_a_detached_run() {
    let sent = Arc::new(AtomicUsize::new(0));
    let endpoint = build(long(&sent), EndpointBuilder::detached);
    let mut frames = endpoint
        .handle(request(hello().to_string()))
        .await
        .into_body();
    assert!(frames.next().await.is_some());
    tokio::time::sleep(Duration::from_secs(30)).await;
    assert!(sent.load(Ordering::SeqCst) < 100, "the run waits first");
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(sent.load(Ordering::SeqCst), 100);
    let answered = send(&endpoint, &hello()).await;
    assert_eq!(answered.status, StatusCode::OK, "the thread is free again");
}

/// Without `detached` a slow reader makes the run wait, and a reader that goes away stops it.
#[tokio::test(start_paused = true)]
async fn a_run_waits_for_its_reader() {
    let sent = Arc::new(AtomicUsize::new(0));
    let endpoint = build(long(&sent), |it| it);
    let mut frames = endpoint
        .handle(request(hello().to_string()))
        .await
        .into_body();
    assert!(frames.next().await.is_some());
    tokio::time::sleep(Duration::from_secs(3_600)).await;
    let before = sent.load(Ordering::SeqCst);
    assert!(before < 100);
    drop(frames);
    tokio::time::sleep(Duration::from_secs(3_600)).await;
    assert_eq!(sent.load(Ordering::SeqCst), before);
}

#[tokio::test]
async fn a_detached_run_that_panics_gives_its_place_back() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    let source = Playing::new(move |_, out| {
        let is_first = counter.fetch_add(1, Ordering::SeqCst) == 0;
        async move {
            begin(&out).await;
            assert!(!is_first, "a mistake in the program");
            finish(&out).await;
            Ok(())
        }
    });
    let endpoint = build(source, |it| it.detached().max_detached(1));
    let broken = send(&endpoint, &hello()).await;
    assert!(!broken.text.contains("RUN_FINISHED"));
    let answered = send(&endpoint, &hello()).await;
    assert!(answered.text.contains("RUN_FINISHED"));
}

/// A client can answer the last event at once.
#[tokio::test]
async fn the_thread_is_free_when_the_last_event_arrives() {
    let endpoint = build(quick(), EndpointBuilder::detached);
    for _ in 0..50 {
        let body = request(hello().to_string());
        let mut frames = endpoint.handle(body).await.into_body();
        loop {
            let frame = frames.next().await.expect("the end of the run");
            if String::from_utf8_lossy(&frame).contains("RUN_FINISHED") {
                break;
            }
        }
        let answered = send(&endpoint, &hello()).await;
        assert_eq!(answered.status, StatusCode::OK);
    }
}

/// Two people with the same thread id do not block each other, and one person cannot start two runs in a thread.
#[tokio::test]
async fn a_thread_is_busy_only_for_its_own_scope() {
    let gate = Arc::new(Semaphore::new(0));
    let waits = Arc::clone(&gate);
    let source = Playing::new(move |_, out| {
        let waits = Arc::clone(&waits);
        async move {
            begin(&out).await;
            waits.acquire().await.unwrap().forget();
            finish(&out).await;
            Ok(())
        }
    });
    let endpoint = open_to_state(source).keepalive(None).detached();
    let endpoint = endpoint.build().unwrap();
    let of = |scope: &str| joined(&[hello(), json!({"state": {"scope": scope}})]).to_string();
    let first = endpoint.handle(request(of("anna"))).await;
    let second = endpoint.handle(request(of("ben"))).await;
    let third = endpoint.handle(request(of("anna"))).await;
    assert_eq!(first.status(), StatusCode::OK);
    assert_eq!(second.status(), StatusCode::OK);
    assert_eq!(third.status(), StatusCode::CONFLICT);
    gate.add_permits(2);
    for answer in [first, second] {
        assert!(read_all(answer).await.text.contains("RUN_FINISHED"));
    }
}
