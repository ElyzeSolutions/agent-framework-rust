//! Operations of entities: order, failures, parallel work, and the end of a worker.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use agent_framework_core::types::ErrorKind;
use agent_framework_durable::backend::EntitySignal;
use agent_framework_durable::worker::{EntityCall, EntityReply, Fault, StateWrite};
use agent_framework_durable::{Backend, MemoryHub, Scheduler, Tasks, Worker};
use agent_framework_testkit::{ManualClock, in_time};
use serde_json::json;
use tokio::sync::{Barrier, Notify};

use super::{counters, id, signal, start, until_state};

#[tokio::test]
async fn operations_run_in_order_and_a_failure_changes_nothing() {
    let hub = MemoryHub::new();
    let _worker = start(&hub, counters());
    assert_eq!(hub.entity(&id("a")).await.unwrap(), None);
    for (operation, input) in [("add", 2), ("fail", 0), ("panic", 0), ("add", 3)] {
        hub.signal(signal("a", operation, input)).await.unwrap();
    }
    until_state(&hub, "a", Some("5")).await;
    hub.signal(signal("a", "delete", 0)).await.unwrap();
    until_state(&hub, "a", None).await;
}

#[tokio::test]
async fn a_signal_for_later_waits_for_the_clock() {
    let clock = ManualClock::new();
    let hub = MemoryHub::with_clock(Arc::new(clock.clone()));
    let _worker = start(&hub, counters());
    let month = Duration::from_hours(30 * 24);
    let time = agent_framework_core::Clock::wall(&clock) + month;
    hub.signal(signal("a", "add", 1).at(time)).await.unwrap();
    hub.signal(signal("a", "add", 10)).await.unwrap();
    until_state(&hub, "a", Some("10")).await;
    clock.advance(month + Duration::from_secs(1));
    until_state(&hub, "a", Some("11")).await;
}

/// A clock can show times that the scheduler does not know.
#[tokio::test]
async fn a_signal_for_an_impossible_time_is_an_error() {
    let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = server.local_addr().unwrap().port();
    let scheduler = Scheduler::emulator(port, "default").await.unwrap();
    let far = [10_000_000_000_000, 253_402_300_800].map(Duration::from_secs);
    let times = far.map(|far| UNIX_EPOCH.checked_add(far));
    let before = UNIX_EPOCH.checked_sub(Duration::from_secs(62_135_596_801));
    for time in times.into_iter().chain([before]).flatten() {
        let backends: [&dyn Backend; 2] = [&scheduler, &MemoryHub::new()];
        for backend in backends {
            let sent = in_time(backend.signal(signal("a", "add", 1).at(time))).await;
            assert_eq!(sent.unwrap_err().kind(), ErrorKind::InvalidValue);
        }
    }
}

/// The host of the SDK does one operation at a time, and then a long turn would block all others.
#[tokio::test]
async fn two_entities_work_at_the_same_time() {
    let both = Arc::new(Barrier::new(2));
    let mut tasks = Tasks::new();
    let handler = move |_: EntityCall| -> super::Reply {
        let both = Arc::clone(&both);
        Box::pin(async move {
            both.wait().await;
            Ok(EntityReply {
                state: StateWrite::Replace("1".to_owned()),
                ..EntityReply::default()
            })
        })
    };
    tasks.entity("counter", handler).unwrap();
    let hub = MemoryHub::new();
    let _worker = start(&hub, Arc::new(tasks));
    hub.signal(signal("a", "add", 1)).await.unwrap();
    hub.signal(signal("b", "add", 1)).await.unwrap();
    until_state(&hub, "a", Some("1")).await;
    until_state(&hub, "b", Some("1")).await;
}

/// The first call waits for ever, or until the worker ends. The next one writes its number.
fn stuck(calls: &Arc<AtomicU32>, started: &Arc<Notify>, looks_at_end: bool) -> Arc<Tasks> {
    let (calls, started) = (Arc::clone(calls), Arc::clone(started));
    let mut tasks = Tasks::new();
    let handler = move |call: EntityCall| -> super::Reply {
        let number = calls.fetch_add(1, Ordering::SeqCst) + 1;
        let started = Arc::clone(&started);
        Box::pin(async move {
            if number == 1 {
                started.notify_one();
                if looks_at_end {
                    call.ending.stopped().await;
                    return Err(Fault::Redeliver);
                }
                std::future::pending::<()>().await;
            }
            Ok(EntityReply {
                state: StateWrite::Replace(number.to_string()),
                ..EntityReply::default()
            })
        })
    };
    tasks.entity("counter", handler).unwrap();
    Arc::new(tasks)
}

#[tokio::test]
async fn the_step_of_a_dead_worker_goes_to_the_next_one() {
    let (calls, started) = (Arc::default(), Arc::default());
    let tasks = stuck(&calls, &started, false);
    let hub = MemoryHub::new();
    let worker = start(&hub, Arc::clone(&tasks));
    hub.signal(signal("a", "add", 1)).await.unwrap();
    in_time(started.notified()).await;
    drop(worker);
    let _next = start(&hub, tasks);
    until_state(&hub, "a", Some("2")).await;
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_worker_that_stops_gives_its_step_back() {
    let (calls, started) = (Arc::default(), Arc::default());
    let tasks = stuck(&calls, &started, true);
    let hub = MemoryHub::new();
    let worker = Worker {
        grace: Duration::from_millis(20),
        ..Worker::default()
    };
    let worker = worker.start_in_memory(&hub, Arc::clone(&tasks)).unwrap();
    hub.signal(signal("a", "add", 1)).await.unwrap();
    in_time(started.notified()).await;
    in_time(worker.stop()).await.unwrap();
    hub.signal(signal("b", "add", 1)).await.unwrap();
    assert_eq!(hub.entity(&id("a")).await.unwrap(), None);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let _next = start(&hub, tasks);
    // Both run at the same time, so each of them can be the second call.
    in_time(async {
        loop {
            let a = hub.entity(&id("a")).await.unwrap();
            let b = hub.entity(&id("b")).await.unwrap();
            if let (Some(a), Some(b)) = (a, b) {
                assert_ne!(a, b);
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    assert_eq!(calls.load(Ordering::SeqCst), 3);
}

/// A running step ends in the normal way when it needs less than the grace.
#[tokio::test]
async fn a_worker_that_stops_waits_for_its_step() {
    let (go, started) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let mut tasks = Tasks::new();
    let gates = (Arc::clone(&go), Arc::clone(&started));
    let handler = move |_: EntityCall| -> super::Reply {
        let (go, started) = gates.clone();
        Box::pin(async move {
            started.notify_one();
            go.notified().await;
            Ok(EntityReply {
                state: StateWrite::Replace("7".to_owned()),
                ..EntityReply::default()
            })
        })
    };
    tasks.entity("counter", handler).unwrap();
    let hub = MemoryHub::new();
    let worker = start(&hub, Arc::new(tasks));
    hub.signal(signal("a", "add", 1)).await.unwrap();
    in_time(started.notified()).await;
    let stopping = tokio::spawn(worker.stop());
    go.notify_one();
    in_time(stopping).await.unwrap().unwrap();
    assert_eq!(hub.entity(&id("a")).await.unwrap().as_deref(), Some("7"));
}

#[tokio::test]
async fn an_entity_sends_signals_with_its_commit() {
    let mut tasks = Tasks::new();
    let handler = |call: EntityCall| -> super::Reply {
        let mut signals = Vec::new();
        if call.entity.key() == "a" {
            signals.push(EntitySignal::new(id("b"), "add", Some(json!(4))));
        }
        let input = call.input.unwrap().to_string();
        Box::pin(std::future::ready(Ok(EntityReply {
            state: StateWrite::Replace(input),
            signals,
            ..EntityReply::default()
        })))
    };
    tasks.entity("counter", handler).unwrap();
    let hub = MemoryHub::new();
    let _worker = start(&hub, Arc::new(tasks));
    hub.signal(signal("a", "add", 1)).await.unwrap();
    until_state(&hub, "b", Some("4")).await;
}

#[test]
fn a_name_is_there_once_and_without_case() {
    let mut tasks = Tasks::new();
    tasks.entity("Counter", super::counter).unwrap();
    for name in ["counter", "COUNTER", "", "a@b"] {
        let error = tasks.entity(name, super::counter).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue, "{name}");
    }
    let shown = format!("{tasks:?}");
    assert!(shown.contains("counter"), "{shown}");
}

/// The input is the text of a conversation.
#[tokio::test]
async fn errors_and_debug_have_no_input() {
    let secret = "SECRET-TEXT";
    let hub = MemoryHub::new();
    let huge = json!(format!("{secret}{}", "x".repeat(5_000_000)));
    let error = hub.signal(EntitySignal::new(id("a"), "add", Some(huge)));
    let error = error.await.unwrap_err();
    assert!(!format!("{error:?} {error}").contains(secret), "{error}");
    let signal = EntitySignal::new(id("a"), "add", Some(json!(secret)));
    assert!(!format!("{signal:?}").contains(secret));
    let state = StateWrite::Replace(secret.to_owned());
    assert_eq!(format!("{state:?}"), "Replace(11 bytes)");
}

#[tokio::test]
async fn a_worker_needs_at_least_one_step() {
    let worker = Worker {
        parallel: 0,
        ..Worker::default()
    };
    let error = worker.start_in_memory(&MemoryHub::new(), counters());
    assert_eq!(error.unwrap_err().kind(), ErrorKind::InvalidValue);
}
