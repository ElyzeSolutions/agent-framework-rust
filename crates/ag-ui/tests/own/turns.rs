//! A conversation has one run at a time.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_ag_ui::Endpoint;
use futures_util::StreamExt as _;
use futures_util::future::join_all;
use http::StatusCode;
use tokio::time::{Instant, sleep};

use crate::support::*;

const WORK: Duration = Duration::from_secs(10);

/// How many runs of each scope and thread work now, and the most of them at one moment.
#[derive(Clone, Default)]
struct Busy(Arc<Mutex<BTreeMap<String, (usize, usize)>>>);

impl Busy {
    fn begin(&self, key: &str) {
        let mut all = self.0.lock().unwrap();
        let (now, most) = all.entry(key.to_owned()).or_default();
        *now += 1;
        *most = (*most).max(*now);
    }

    fn end(&self, key: &str) {
        self.0.lock().unwrap().get_mut(key).unwrap().0 -= 1;
    }
}

/// Each run works for ten seconds. The scope is in the state of the request.
fn endpoint(busy: &Busy) -> Endpoint {
    let busy = busy.clone();
    let source = Playing::new(move |input, out| {
        let busy = busy.clone();
        async move {
            let key = format!("{:?} {:?}", input.state, input.thread_id);
            busy.begin(&key);
            out.send(bookend("RUN_STARTED", &input)).await;
            sleep(WORK).await;
            busy.end(&key);
            out.send(bookend("RUN_FINISHED", &input)).await;
            Ok(())
        }
    });
    open_to_state(source).keepalive(None).build().unwrap()
}

fn of(scope: &str, thread: &str) -> Value {
    let state = json!({"runId": "run", "state": {"scope": scope}});
    joined(&[user_in(thread, "Hello"), state])
}

#[tokio::test(start_paused = true)]
async fn two_requests_of_a_thread_run_one_after_the_other() {
    let busy = Busy::default();
    let endpoint = endpoint(&busy);
    let start = Instant::now();
    let bodies = [
        of("anna", "one"),
        of("anna", "one"),
        of("anna", "two"),
        of("ben", "one"),
    ];
    let runs = bodies.iter().map(|body| async {
        let answered = read_all(endpoint.handle(request(body.to_string())).await).await;
        assert!(answered.text.contains("RUN_FINISHED"));
        start.elapsed().as_secs()
    });
    assert_eq!(join_all(runs).await, [10, 20, 10, 10]);
    let all = busy.0.lock().unwrap();
    assert_eq!(all.len(), 3);
    assert!(all.values().all(|&it| it == (0, 1)), "{all:?}");
}

/// The old answer is still open when the client says the next thing. It must not wait for itself.
#[tokio::test(start_paused = true)]
async fn the_last_event_comes_when_the_thread_is_free() {
    let endpoint = endpoint(&Busy::default());
    let body = of("anna", "one");
    let mut frames = endpoint.handle(request(body.to_string())).await.into_body();
    loop {
        let frame = frames.next().await.expect("the end of the run");
        if String::from_utf8_lossy(&frame).contains("RUN_FINISHED") {
            break;
        }
    }
    let start = Instant::now();
    let answered = read_all(endpoint.handle(request(body.to_string())).await).await;
    assert!(answered.text.contains("RUN_FINISHED"));
    assert_eq!(start.elapsed(), WORK);
    drop(frames);
}

/// The next request does not wait for ever for a reader that has stopped. When that reader is gone, the thread is free.
#[tokio::test(start_paused = true)]
async fn a_reader_that_stops_does_not_hold_its_thread() {
    let busy = Busy::default();
    let endpoint = endpoint(&busy);
    let body = of("anna", "one");
    let mut frames = endpoint.handle(request(body.to_string())).await.into_body();
    assert!(frames.next().await.is_some());

    let start = Instant::now();
    let answered = read_all(endpoint.handle(request(body.to_string())).await).await;
    assert_eq!(answered.status, StatusCode::OK);
    let events = answered.events();
    assert_eq!(each(&events, "type"), json!(["RUN_STARTED", "RUN_ERROR"]));
    assert_eq!(events[0]["runId"], "run");
    assert_eq!(codes(&events), json!(["THREAD_BUSY"]));
    assert_eq!(start.elapsed(), Duration::from_mins(1));

    drop(frames);
    let start = Instant::now();
    let answered = read_all(endpoint.handle(request(body.to_string())).await).await;
    assert!(answered.text.contains("RUN_FINISHED"));
    assert_eq!(start.elapsed(), WORK);
}
