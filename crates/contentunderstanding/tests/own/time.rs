//! Slow services, and runs that somebody stops.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use agent_framework_contentunderstanding::DocumentStatus;
use agent_framework_core::{ContextProvider, Session, Turn};
use agent_framework_testkit::{FakeTransport, HttpReply, in_time};
use agent_framework_transport::TransportErrorKind;
use http::Method;
use serde_json::json;
use tokio::time::{Instant, timeout};

use crate::support::{
    FakeStore, accepted, before, file_search, has_note, listed, message, notes, pdf, pdf_service,
    provider, restored, result, service_with, started, state, status, succeeded, waiting_session,
};

/// A service that has the results only when the test says so.
fn slow_service() -> (FakeTransport, Arc<AtomicBool>) {
    let is_ready = Arc::new(AtomicBool::new(false));
    let ready = Arc::clone(&is_ready);
    let service = FakeTransport::new().otherwise(HttpReply::decide(move |request| {
        if request.method == Method::POST {
            accepted(0)
        } else if ready.load(Ordering::Relaxed) {
            succeeded(&result("pdf"))
        } else {
            HttpReply::json(&json!({"status": "Running"}))
        }
    }));
    (service, is_ready)
}

#[tokio::test(start_paused = true)]
async fn a_slow_file_comes_in_a_later_run_after_a_restart() {
    let (service, is_ready) = slow_service();
    let session = Session::new();
    let started_at = Instant::now();
    let turn = before(
        &provider(&service),
        &session,
        message("Read", [pdf("a.pdf")]),
    )
    .await;
    assert_eq!(
        notes(&turn),
        ["Document 'a.pdf' is being analyzed. Ask about it again in a moment."]
    );
    assert_eq!(started_at.elapsed(), Duration::from_secs(5));

    let first = turn;

    // It is still not ready.
    let session = restored(&session);
    let turn = before(&provider(&service), &session, message("Ready?", [])).await;
    assert_eq!(notes(&turn), [""; 0]);
    assert_eq!(
        state(&session)["_pending_tokens"]["a.pdf"]["continuation_token"],
        "op0"
    );

    is_ready.store(true, Ordering::Relaxed);
    let session = restored(&session);
    let provider = provider(&service);
    let turn = before(&provider, &session, message("Ready?", [])).await;
    assert!(notes(&turn)[0].contains("Contoso"));
    assert_eq!(
        notes(&turn)[1],
        "Document 'a.pdf' analysis is now complete. The content is provided above."
    );
    assert_eq!(status(&provider, &session, "a.pdf"), DocumentStatus::Ready);
    assert_eq!(started(&service), 1);
    // The tool of a run shows its own session, also when somebody keeps the tool.
    assert_eq!(listed(&turn).await[0]["status"], "ready");
    assert_eq!(listed(&first).await[0]["status"], "analyzing");

    // The text comes one time only.
    let turn = before(&provider, &session, message("And now?", [])).await;
    assert_eq!(notes(&turn), [""; 0]);
}

/// Several slow files do not add up their times.
#[tokio::test(start_paused = true)]
async fn files_are_read_at_the_same_time() {
    let (service, _) = slow_service();
    let files = ["a.pdf", "b.pdf", "c.pdf"].map(pdf);
    let session = Session::new();
    let began = Instant::now();
    let turn = before(&provider(&service), &session, message("Read", files)).await;
    assert_eq!(began.elapsed(), Duration::from_secs(5));
    // The notes keep the order of the files.
    let names = ["'a.pdf'", "'b.pdf'", "'c.pdf'"];
    assert!(
        notes(&turn)
            .iter()
            .zip(names)
            .all(|(note, name)| note.contains(name))
    );
}

#[tokio::test(start_paused = true)]
async fn a_short_failure_does_not_lose_a_file() {
    let service = service_with(HttpReply::Fail(TransportErrorKind::Connect));
    let (provider, session) = (provider(&service), waiting_session("a.pdf"));
    before(&provider, &session, message("Ready?", [])).await;
    assert_eq!(
        status(&provider, &session, "a.pdf"),
        DocumentStatus::Analyzing
    );
    assert!(state(&session)["_pending_tokens"]["a.pdf"].is_object());
}

/// The person can send the same file again.
#[tokio::test(start_paused = true)]
async fn a_stopped_run_leaves_no_trace_in_the_session() {
    let (service, is_ready) = slow_service();
    let provider = provider(&service);
    let session = Session::new();
    let mut turn = Turn::default();
    turn.session = session.clone();
    turn.input = message("Read", [pdf("a.pdf")]);
    let run = timeout(Duration::from_secs(1), provider.before_run(&mut turn));
    assert!(run.await.is_err());
    drop(turn);
    assert!(state(&session).is_null());

    is_ready.store(true, Ordering::Relaxed);
    let turn = before(&provider, &session, message("Read", [pdf("a.pdf")])).await;
    assert!(!has_note(&turn, "already uploaded"));
    assert!(has_note(&turn, "Contoso"));
}

#[tokio::test(start_paused = true)]
async fn without_a_limit_the_run_waits_to_the_end() {
    let (service, is_ready) = slow_service();
    let provider = provider(&service).with_max_wait(None);
    let session = Session::new();
    let ready = async {
        tokio::time::sleep(Duration::from_secs(300)).await;
        is_ready.store(true, Ordering::Relaxed);
    };
    let mut turn = Turn::default();
    turn.session = session.clone();
    turn.input = message("Read", [pdf("a.pdf")]);
    let (run, ()) = tokio::join!(provider.before_run(&mut turn), ready);
    run.unwrap();
    assert_eq!(status(&provider, &session, "a.pdf"), DocumentStatus::Ready);
}

/// One provider serves many sessions at the same time.
#[tokio::test]
async fn two_sessions_at_once_do_not_mix() {
    let service = pdf_service();
    let provider = provider(&service);
    let (one, two) = (Session::new(), Session::new());
    let (first, second) = in_time(async {
        tokio::join!(
            before(&provider, &one, message("Read", [pdf("one.pdf")])),
            before(&provider, &two, message("Read", [pdf("two.pdf")])),
        )
    })
    .await;
    assert!(has_note(&first, "one.pdf") && !has_note(&first, "two.pdf"));
    assert!(has_note(&second, "two.pdf") && !has_note(&second, "one.pdf"));
    assert_eq!(provider.documents(&one).unwrap().len(), 1);
}

/// Each run changes only its own files in the state.
#[tokio::test(start_paused = true)]
async fn two_runs_of_one_session_at_once_keep_all_files() {
    let (service, is_ready) = slow_service();
    let (provider, session) = (provider(&service), waiting_session("old.pdf"));
    let ready = async {
        tokio::time::sleep(Duration::from_secs(4)).await;
        is_ready.store(true, Ordering::Relaxed);
    };
    tokio::join!(
        before(&provider, &session, message("Read", [pdf("one.pdf")])),
        before(&provider, &session, message("Read", [pdf("two.pdf")])),
        ready,
    );
    for name in ["old.pdf", "one.pdf", "two.pdf"] {
        assert_eq!(status(&provider, &session, name), DocumentStatus::Ready);
    }
    assert_eq!(state(&session)["_pending_tokens"], json!({}));

    is_ready.store(false, Ordering::Relaxed);
    tokio::join!(
        before(&provider, &session, message("Read", [pdf("three.pdf")])),
        before(&provider, &session, message("Read", [pdf("four.pdf")])),
    );
    let waiting = &state(&session)["_pending_tokens"];
    assert!(waiting["three.pdf"].is_object() && waiting["four.pdf"].is_object());
}

/// A time that no clock can show is no limit, for a new file and for one of an earlier run.
#[tokio::test]
async fn the_longest_wait_is_no_limit() {
    let store = FakeStore::default();
    let provider = provider(&pdf_service())
        .with_file_search(file_search(&store))
        .with_max_wait(Duration::MAX);
    let session = Session::new();
    before(&provider, &session, message("Read", [pdf("a.pdf")])).await;
    assert_eq!(status(&provider, &session, "a.pdf"), DocumentStatus::Ready);
    assert_eq!(store.uploads().len(), 1);
}
