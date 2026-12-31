//! Calls with the same writable mount take turns.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::Values;
use agent_framework_monty::MontyError;
use agent_framework_monty::parts::{Turn, Turns};
use agent_framework_testkit::in_time;
use tokio::sync::{Notify, oneshot};
use tokio::task::yield_now;
use tokio::time::sleep;

type Names = Arc<Mutex<Vec<&'static str>>>;

fn turns() -> Arc<Turns> {
    Arc::new(Turns::new(Duration::from_secs(5)))
}

async fn free_turn(turns: &Turns) -> Turn {
    turns.wait(&Values::new()).await.unwrap()
}

/// The values for a call inside of this turn.
fn inside(turn: &Turn) -> Values {
    let mut values = Values::new();
    turn.enter(&mut values);
    values
}

/// Lets each task that is ready do its next step.
async fn settle() {
    for _ in 0..10 {
        yield_now().await;
    }
}

#[tokio::test]
async fn test_calls_take_turns_in_arrival_order() {
    let turns = turns();
    let order = Names::default();
    let active = Arc::new(AtomicUsize::new(0));
    let mut tasks = Vec::new();
    for name in ["first", "second", "third"] {
        let (turns, order) = (Arc::clone(&turns), Arc::clone(&order));
        let active = Arc::clone(&active);
        tasks.push(tokio::spawn(async move {
            let _turn = free_turn(&turns).await;
            assert_eq!(active.fetch_add(1, Ordering::SeqCst), 0);
            order.lock().unwrap().push(name);
            sleep(Duration::from_millis(10)).await;
            active.fetch_sub(1, Ordering::SeqCst);
        }));
        settle().await;
    }
    for task in tasks {
        in_time(task).await.unwrap();
    }
    assert_eq!(*order.lock().unwrap(), ["first", "second", "third"]);
}

#[tokio::test]
async fn test_calls_take_turns_across_event_loops_and_threads() {
    let turns = Arc::new(Turns::new(Duration::from_secs(15)));
    let order = Names::default();
    let first = free_turn(&turns).await;
    let (queued, is_queued) = oneshot::channel();
    let other = {
        let (turns, order) = (Arc::clone(&turns), Arc::clone(&order));
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread();
            let runtime = { runtime }.enable_time().build().unwrap();
            runtime.block_on(async {
                let values = Values::new();
                let mut wait = std::pin::pin!(turns.wait(&values));
                // One step puts the call into the queue.
                assert!(
                    futures_util::future::poll_immediate(&mut wait)
                        .await
                        .is_none()
                );
                queued.send(()).unwrap();
                let _turn = wait.await.unwrap();
                order.lock().unwrap().push("another loop");
                sleep(Duration::from_millis(10)).await;
            });
        })
    };
    in_time(is_queued).await.unwrap();
    let later = {
        let (turns, order) = (Arc::clone(&turns), Arc::clone(&order));
        tokio::spawn(async move {
            let _turn = free_turn(&turns).await;
            order.lock().unwrap().push("later");
        })
    };
    settle().await;
    order.lock().unwrap().push("first");
    drop(first);
    in_time(later).await.unwrap();
    other.join().unwrap();
    assert_eq!(*order.lock().unwrap(), ["first", "another loop", "later"]);
}

#[tokio::test]
async fn test_call_fails_when_its_turn_does_not_come_in_time() {
    let turns = Turns::new(Duration::from_millis(200));
    let holder = free_turn(&turns).await;
    let error = in_time(turns.wait(&Values::new())).await.unwrap_err();
    assert!(matches!(error, MontyError::Busy(_)));
    assert!(error.to_string().contains("Timed out after 0.2 seconds"));
    drop(holder);
    // The failed call left the queue.
    drop(in_time(free_turn(&turns)).await);
}

/// A call that waits and then says that it ran.
fn waiter(turns: &Arc<Turns>, ran: &Names, name: &'static str) -> tokio::task::JoinHandle<()> {
    let (turns, ran) = (Arc::clone(turns), Arc::clone(ran));
    tokio::spawn(async move {
        let _turn = free_turn(&turns).await;
        ran.lock().unwrap().push(name);
    })
}

#[tokio::test]
async fn test_cancelled_waiter_leaves_the_queue_without_losing_the_turn() {
    let (turns, ran) = (turns(), Names::default());
    let holder = free_turn(&turns).await;
    let cancelled = waiter(&turns, &ran, "cancelled");
    settle().await;
    let survivor = waiter(&turns, &ran, "survivor");
    settle().await;
    cancelled.abort();
    drop(holder);
    in_time(survivor).await.unwrap();
    assert!(cancelled.await.unwrap_err().is_cancelled());
    assert_eq!(*ran.lock().unwrap(), ["survivor"]);
}

#[tokio::test]
async fn test_waiter_cancelled_after_the_turn_was_handed_to_it_passes_the_turn_on() {
    let (turns, ran) = (turns(), Names::default());
    let holder = free_turn(&turns).await;
    let cancelled = waiter(&turns, &ran, "cancelled");
    settle().await;
    let survivor = waiter(&turns, &ran, "survivor");
    settle().await;
    // The turn goes to the first call, and its task did not run yet.
    drop(holder);
    cancelled.abort();
    in_time(survivor).await.unwrap();
    assert!(cancelled.await.unwrap_err().is_cancelled());
    assert_eq!(*ran.lock().unwrap(), ["survivor"]);
}

#[test]
fn test_release_skips_a_waiter_whose_event_loop_is_closed() {
    let new_loop = || {
        let mut builder = tokio::runtime::Builder::new_current_thread();
        builder.enable_time().build().unwrap()
    };
    let (turns, ran) = (turns(), Names::default());
    let (live, closed) = (new_loop(), new_loop());
    let holder = live.block_on(free_turn(&turns));
    closed.block_on(async {
        waiter(&turns, &ran, "abandoned");
        settle().await;
    });
    drop(closed);
    live.block_on(async {
        let live = waiter(&turns, &ran, "live");
        settle().await;
        drop(holder);
        in_time(live).await.unwrap();
    });
    assert_eq!(*ran.lock().unwrap(), ["live"]);
}

#[tokio::test]
async fn test_call_made_while_holding_the_gate_does_not_wait_for_it() {
    let turns = turns();
    let outer = free_turn(&turns).await;
    let values = inside(&outer);
    let nested = in_time(turns.wait(&values)).await.unwrap();
    // A call inside of the nested one knows the turn too.
    drop(in_time(turns.wait(&inside(&nested))).await.unwrap());
    let (one, other) = tokio::join!(turns.wait(&values), turns.wait(&values));
    assert!(one.is_ok() && other.is_ok());
    let turns = Arc::clone(&turns);
    let thread = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().build();
        runtime.unwrap().block_on(turns.wait(&values)).is_ok()
    });
    assert!(thread.join().unwrap());
}

#[tokio::test]
async fn test_turn_lasts_until_a_call_started_inside_it_has_ended() {
    let (turns, entered) = (turns(), Names::default());
    let outer = free_turn(&turns).await;
    let background = turns.wait(&inside(&outer)).await.unwrap();
    drop(outer);
    let later = waiter(&turns, &entered, "later");
    sleep(Duration::from_millis(50)).await;
    assert!(entered.lock().unwrap().is_empty());
    drop(background);
    in_time(later).await.unwrap();
    assert_eq!(*entered.lock().unwrap(), ["later"]);
}

#[tokio::test]
async fn test_call_started_by_a_running_call_after_the_turn_holder_ended_does_not_wait() {
    let turns = turns();
    let outer = free_turn(&turns).await;
    let values = inside(&outer);
    let _background = turns.wait(&values).await.unwrap();
    drop(outer);
    drop(in_time(turns.wait(&values)).await.unwrap());
}

#[tokio::test]
async fn test_call_that_outlives_the_hold_that_started_it_waits_for_its_turn() {
    let (turns, entered) = (turns(), Names::default());
    let outer = free_turn(&turns).await;
    let values = inside(&outer);
    drop(outer);
    let other = free_turn(&turns).await;
    let start = Arc::new(Notify::new());
    let late = {
        let (turns, entered) = (Arc::clone(&turns), Arc::clone(&entered));
        let start = Arc::clone(&start);
        tokio::spawn(async move {
            start.notified().await;
            let _turn = turns.wait(&values).await.unwrap();
            entered.lock().unwrap().push("late");
        })
    };
    start.notify_one();
    sleep(Duration::from_millis(50)).await;
    assert!(entered.lock().unwrap().is_empty());
    drop(other);
    in_time(late).await.unwrap();
    assert_eq!(*entered.lock().unwrap(), ["late"]);
}
