//! Runs that go on without their reader.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use agent_framework_ag_ui::{
    AgUiAgent, AgUiOptions, Endpoint, EndpointBuilder, MemorySnapshots, SnapshotStore,
};
use agent_framework_core::types::{AgentResponseUpdate, Error, ErrorKind};
use agent_framework_testkit::in_time;
use tokio::sync::Semaphore;
use tokio::time::sleep;

use crate::support::*;

fn says_part(text: &str) -> AgentResponseUpdate {
    agent_update(&json!({"contents": said(text), "role": "assistant"}))
}

/// Something that a test waits for, or that waits for a test.
#[derive(Clone)]
struct Signal(Arc<Semaphore>);

impl Signal {
    fn new() -> Self {
        Self(Arc::new(Semaphore::new(0)))
    }

    /// From now on nobody waits.
    fn set(&self) {
        self.0.close();
    }

    async fn wait(&self) {
        assert!(in_time(self.0.acquire()).await.is_err());
    }
}

/// `detached_runs=True` without signs of life.
fn detached(builder: EndpointBuilder) -> EndpointBuilder {
    builder.keepalive(None).detached()
}

fn ids(run: &str, thread: &str, text: &str) -> Value {
    json!({"runId": run, "threadId": thread, "messages": [{"role": "user", "content": text}]})
}

/// Waits until the store has a conversation with this text.
async fn saved(store: &MemorySnapshots, scope: &str, thread: &str, text: &str) {
    in_time(async {
        while !kept(store, scope, thread).await.to_string().contains(text) {
            sleep(Duration::from_millis(2)).await;
        }
    })
    .await;
}

/// Sends the request again until the endpoint takes it.
async fn taken(endpoint: &Endpoint, body: &Value) -> Answered {
    in_time(async {
        loop {
            let answer = send(endpoint, body).await;
            if !matches!(answer.status.as_u16(), 409 | 503) {
                return answer;
            }
            sleep(Duration::from_millis(2)).await;
        }
    })
    .await
}

/// Without `detached` nothing limits how many runs one thread has, as they live only as long as their readers.
#[tokio::test]
async fn test_add_endpoint_detached_runs_default_is_disabled() {
    let source = Playing::new(|_, _| std::future::pending());
    let endpoint = endpoint(source);
    let body = || request(ids("run", "thread", "Start").to_string());
    let one = endpoint.handle(body()).await;
    let other = endpoint.handle(body()).await;
    assert_eq!((one.status().as_u16(), other.status().as_u16()), (200, 200));
}

#[tokio::test]
async fn test_add_endpoint_detached_run_limits_have_bounded_defaults() {
    let source = Playing::new(|_, _| std::future::pending());
    let endpoint = detached(open_to_state(source)).build().unwrap();
    let shown = format!("{endpoint:?}");
    assert!(
        shown.contains("max: 32") && shown.contains("timeout: 3600s"),
        "{shown}"
    );
    let mut open = Vec::new();
    for index in 0..33 {
        // One person alone cannot take all places.
        let mut body = ids("run", "thread", "Start");
        body["state"] = json!({"scope": format!("person-{index}")});
        open.push(endpoint.handle(request(body.to_string())).await);
    }
    let refused = open.iter().filter(|answer| answer.status() == 503);
    assert_eq!(refused.count(), 1);
}

#[tokio::test]
async fn test_endpoint_detached_fast_connected_producer_preserves_all_events() {
    for keepalive in [None, Some(Duration::from_secs(15))] {
        let source = Playing::new(|input, out| async move {
            out.send(bookend("RUN_STARTED", &input)).await;
            for index in 0..32 {
                let state = json!({"type": "STATE_SNAPSHOT", "snapshot": {"index": index}});
                out.send(event(&state)).await;
            }
            out.send(bookend("RUN_FINISHED", &input)).await;
            Ok(())
        });
        let endpoint = open_to(source, SCOPE)
            .keepalive(keepalive)
            .detached()
            .build()
            .unwrap();
        let events = ask_endpoint(&endpoint, &ids("fast-run", "fast-thread", "Start")).await;
        assert_eq!(len(&events), 34);
        bookends(&events);
        let states = of_type(&events, "STATE_SNAPSHOT");
        let index: Vec<_> = items(&states)
            .map(|event| event["snapshot"]["index"].as_u64())
            .collect();
        assert_eq!(index, (0..32).map(Some).collect::<Vec<_>>());
    }
}

/// Says "first", waits, says 32 parts and then calls `done`.
fn long(release: &Signal, done: &Signal) -> Acting {
    let (release, done) = (release.clone(), done.clone());
    Acting::new(move |_, out| {
        let (release, done) = (release.clone(), done.clone());
        async move {
            out.send(says_part("first")).await;
            release.wait().await;
            for index in 0..32 {
                out.send(says_part(&format!("-chunk-{index}"))).await;
            }
            done.set();
            Ok(())
        }
    })
}

fn keeping(agent: Acting, store: &Arc<MemorySnapshots>) -> AgUiAgent {
    let store: Arc<dyn SnapshotStore> = Arc::<MemorySnapshots>::clone(store);
    AgUiAgent::with_options(agent, AgUiOptions::new().shared_snapshots(store))
}

#[tokio::test]
async fn test_endpoint_detached_run_completes_and_saves_after_client_disconnect() {
    for keepalive in [None, Some(Duration::from_millis(10))] {
        let (release, done, store) = (Signal::new(), Signal::new(), Arc::default());
        let agent = keeping(long(&release, &done), &store);
        let endpoint = open_to_state(agent)
            .keepalive(keepalive)
            .detached()
            .build()
            .unwrap();
        let mut input = ids("run-detached", "thread-detached", "Start");
        input["state"] = json!({"scope": "tenant-a"});
        send_until(&endpoint, &input, "TEXT_MESSAGE_CONTENT").await;
        assert!(!done.0.is_closed());

        release.set();
        done.wait().await;
        saved(&store, "tenant-a", "thread-detached", "chunk-31").await;
    }
}

#[tokio::test(start_paused = true)]
async fn test_endpoint_detached_run_completes_when_response_stream_never_starts() {
    let (release, done, store) = (Signal::new(), Signal::new(), Arc::default());
    release.set();
    let agent = keeping(long(&release, &done), &store);
    let endpoint = detached(open_to(agent, "tenant-a")).build().unwrap();
    let body = ids("unstarted-run", "unstarted-thread", "Start").to_string();
    let answer = endpoint.handle(request(body)).await;
    assert_eq!(answer.status(), 200);

    done.wait().await;
    saved(&store, "tenant-a", "unstarted-thread", "chunk-31").await;
    drop(answer);
}

#[tokio::test(start_paused = true)]
async fn test_endpoint_exactly_full_unstarted_stream_releases_detached_capacity() {
    let count = Arc::new(AtomicUsize::new(0));
    let source = Playing::new(move |input, out| {
        let is_first = count.fetch_add(1, Ordering::SeqCst) == 0;
        async move {
            if is_first {
                for index in 0..16 {
                    let state = json!({"type": "STATE_SNAPSHOT", "snapshot": {"index": index}});
                    out.send(event(&state)).await;
                }
                return Ok(());
            }
            out.send(bookend("RUN_STARTED", &input)).await;
            out.send(bookend("RUN_FINISHED", &input)).await;
            Ok(())
        }
    });
    let endpoint = detached(open_to(source, SCOPE))
        .max_detached(1)
        .build()
        .unwrap();
    let body = ids("unstarted-run", "unstarted-thread", "Start").to_string();
    let unread = endpoint.handle(request(body)).await;
    let answer = taken(&endpoint, &ids("retry-run", "retry-thread", "Retry")).await;
    has_type(&answer.events(), "RUN_FINISHED");
    drop(unread);
}

/// Says when it is dropped.
struct OnDrop(Signal);

impl Drop for OnDrop {
    fn drop(&mut self) {
        self.0.set();
    }
}

#[tokio::test]
async fn test_endpoint_disconnect_still_cancels_run_by_default() {
    let (closed, completed) = (Signal::new(), Arc::new(AtomicBool::new(false)));
    let agent = {
        let (closed, completed) = (closed.clone(), Arc::clone(&completed));
        Acting::new(move |_, out| {
            let (closed, completed) = (OnDrop(closed.clone()), Arc::clone(&completed));
            async move {
                let _closed = closed;
                out.send(says_part("first")).await;
                sleep(Duration::from_millis(50)).await;
                completed.store(true, Ordering::SeqCst);
                Ok(())
            }
        })
    };
    let store = Arc::default();
    let endpoint = open_to(keeping(agent, &store), "tenant-a")
        .keepalive(None)
        .build()
        .unwrap();
    let input = ids("run-cancelled", "thread-cancelled", "Start");
    send_until(&endpoint, &input, "TEXT_MESSAGE_CONTENT").await;
    closed.wait().await;
    sleep(Duration::from_millis(100)).await;
    assert!(!completed.load(Ordering::SeqCst));
    assert!(
        kept(&*store, "tenant-a", "thread-cancelled")
            .await
            .is_null()
    );
}

#[tokio::test]
async fn test_endpoint_detached_workflow_runner_completes_after_disconnect() {
    let (release, done) = (Signal::new(), Signal::new());
    let source = {
        let (release, done) = (release.clone(), done.clone());
        Playing::new(move |input, out| {
            let (release, done) = (release.clone(), done.clone());
            async move {
                out.send(bookend("RUN_STARTED", &input)).await;
                out.send(event(
                    &json!({"type": "STATE_SNAPSHOT", "snapshot": {"started": true}}),
                ))
                .await;
                release.wait().await;
                done.set();
                out.send(bookend("RUN_FINISHED", &input)).await;
                Ok(())
            }
        })
    };
    let endpoint = detached(open_to(source, SCOPE)).build().unwrap();
    send_until(
        &endpoint,
        &ids("workflow-run", "workflow-thread", "Start"),
        "STATE_SNAPSHOT",
    )
    .await;
    assert!(!done.0.is_closed());
    release.set();
    done.wait().await;
}

#[tokio::test]
async fn test_endpoint_detached_connected_failure_emits_run_error_and_completes() {
    let agent =
        Acting::new(|_, _| async { Err(Error::new(ErrorKind::ChatClient, "detached failure")) });
    let endpoint = detached(open_to(AgUiAgent::new(agent), SCOPE))
        .build()
        .unwrap();
    let events = ask_endpoint(&endpoint, &ids("run-error", "thread-error", "Start")).await;
    let errors = of_type(&events, "RUN_ERROR");
    assert_eq!(len(&errors), 1);
    assert_eq!(errors[0]["code"], "ChatClient");
}

/// Waits for `release` when the person says "first".
fn waits_first(release: &Signal) -> AgUiAgent {
    let release = release.clone();
    AgUiAgent::new(Acting::new(move |request, out| {
        let release = release.clone();
        async move {
            let text = request.input.last().unwrap().text();
            out.send(says_part(&format!("started-{text}"))).await;
            if text == "first" {
                release.wait().await;
            }
            out.send(says_part("-done")).await;
            Ok(())
        }
    }))
}

#[tokio::test]
async fn test_endpoint_detached_run_admission_is_bounded() {
    let release = Signal::new();
    let builder = detached(open_to(waits_first(&release), SCOPE));
    let endpoint = builder.max_detached(1).build().unwrap();
    send_until(
        &endpoint,
        &ids("first-run", "first-thread", "first"),
        "TEXT_MESSAGE_CONTENT",
    )
    .await;

    let second = ids("second-run", "second-thread", "second");
    let refused = send(&endpoint, &second).await;
    assert_eq!(refused.status, 503);
    assert!(refused.text.contains("capacity is exhausted"));

    release.set();
    assert_eq!(taken(&endpoint, &second).await.status, 200);
}

#[tokio::test]
async fn test_endpoint_snapshot_hydration_bypasses_detached_run_capacity() {
    let (release, done) = (Signal::new(), Signal::new());
    let stored = json!({"messages": [{"id": "stored-user", "role": "user", "content": "Stored safe point"}]});
    let store = store_with("tenant-a", "capacity-thread", &stored).await;
    let agent = keeping(long(&release, &done), &store);
    let endpoint = detached(open_to(agent, "tenant-a"))
        .max_detached(1)
        .build()
        .unwrap();
    send_until(
        &endpoint,
        &ids("active-run", "capacity-thread", "Start"),
        "TEXT_MESSAGE_CONTENT",
    )
    .await;

    let look = json!({"runId": "hydrate-run", "threadId": "capacity-thread", "messages": []});
    let events = ask_endpoint(&endpoint, &look).await;
    assert!(has(messages_in(&events).to_string(), "Stored safe point"));

    release.set();
    done.wait().await;
}

#[tokio::test(start_paused = true)]
async fn test_endpoint_detached_run_expires_after_reader_disconnect() {
    let closed = Signal::new();
    let agent = {
        let closed = closed.clone();
        AgUiAgent::new(Acting::new(move |request, out| {
            let closed = OnDrop(closed.clone());
            async move {
                if request.input.last().unwrap().text() == "first" {
                    let _closed = closed;
                    out.send(says_part("started")).await;
                    std::future::pending::<()>().await;
                }
                out.send(says_part("retry-complete")).await;
                Ok(())
            }
        }))
    };
    let builder = detached(open_to(agent, SCOPE)).detached_timeout(Duration::from_millis(50));
    let endpoint = builder.build().unwrap();
    let first = ids("expiring-run", "expiring-thread", "first");
    send_until(&endpoint, &first, "TEXT_MESSAGE_CONTENT").await;
    closed.wait().await;

    let answer = taken(&endpoint, &ids("retry-run", "expiring-thread", "retry")).await;
    assert!(answer.text.contains("retry-complete"));
}

#[tokio::test]
async fn test_endpoint_detached_run_guards_active_scoped_thread_mutations() {
    let (release, done) = (Signal::new(), Signal::new());
    let stored = json!({"messages": [{"id": "stored-user", "role": "user", "content": "Stored"}]});
    let store = store_with("tenant-a", "shared-thread", &stored).await;
    let agent = keeping(long(&release, &done), &store);
    let endpoint = detached(open_to_state(agent)).build().unwrap();
    let input = |scope: &str, more: Value| {
        let mut input = json!({"runId": "run", "threadId": "shared-thread", "messages": [], "state": {"scope": scope}});
        extend(&mut input, &more);
        input
    };
    let speaks = |text: &str| json!({"messages": [{"role": "user", "content": text}]});

    send_until(
        &endpoint,
        &input("tenant-a", speaks("Start tenant A")),
        "TEXT_MESSAGE_CONTENT",
    )
    .await;
    let events = ask_endpoint(&endpoint, &input("tenant-a", json!({}))).await;
    has_type(&events, "MESSAGES_SNAPSHOT");

    let conflict = send(&endpoint, &input("tenant-a", speaks("Race tenant A"))).await;
    assert_eq!(conflict.status, 409);
    assert!(conflict.text.contains("already active"));

    // An agent has no checkpoints, so this is a look at the last state too.
    let checkpoint = json!({"forwardedProps": {"checkpoint_id": "checkpoint-1"}});
    let events = ask_endpoint(&endpoint, &input("tenant-a", checkpoint)).await;
    has_type(&events, "MESSAGES_SNAPSHOT");

    let resume =
        json!([{"interruptId": "approval-1", "status": "resolved", "payload": {"approved": true}}]);
    for props in [
        json!({"resume": resume}),
        json!({"command": {"resume": resume}}),
    ] {
        let body = input("tenant-a", json!({"forwardedProps": props}));
        assert_eq!(send(&endpoint, &body).await.status, 409);
    }

    send_until(
        &endpoint,
        &input("tenant-b", speaks("Start tenant B")),
        "TEXT_MESSAGE_CONTENT",
    )
    .await;
    release.set();
    saved(&store, "tenant-a", "shared-thread", "chunk-31").await;
    saved(&store, "tenant-b", "shared-thread", "chunk-31").await;
    assert_eq!(
        taken(&endpoint, &input("tenant-a", speaks("Continue")))
            .await
            .status,
        200
    );
}
