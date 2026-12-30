//! How a stream ends when somebody stops it, when a layer fails, and when a layer never answers.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{BoxFuture, ResponseStream, StopReason, StopToken, StreamWatch};
use futures_util::StreamExt as _;

use super::logs::warnings_of;

type Numbers = ResponseStream<u32, u32>;
type Log = Arc<Mutex<Vec<String>>>;

fn numbers(count: u32) -> Numbers {
    ResponseStream::generate(move |out| async move {
        for number in 1..=count {
            out.send(number).await;
        }
        Ok(count)
    })
}

fn failure() -> Error {
    Error::new(ErrorKind::InvalidValue, "refused")
}

/// A test that waits for ever fails.
async fn within<T>(work: impl Future<Output = T>) -> T {
    let limit = Duration::from_secs(5);
    tokio::time::timeout(limit, work).await.expect("it hangs")
}

fn lines(log: &Log) -> Vec<String> {
    log.lock().unwrap().clone()
}

/// Notes each end that it sees, with the error behind it.
struct Ends(Log, &'static str);

impl StreamWatch<u32, u32> for Ends {
    fn end(&mut self, end: Result<u32>) -> BoxFuture<'_, Result<u32>> {
        let text = match &end {
            Ok(answer) => format!("{} ok {answer}", self.1),
            Err(error) => {
                let cause = error.detail::<StopReason>().and_then(StopReason::error);
                let cause = cause.map(|error| format!(" because {:?} {error}", error.kind()));
                format!("{} {:?}{}", self.1, error.kind(), cause.unwrap_or_default())
            }
        };
        self.0.lock().unwrap().push(text);
        Box::pin(std::future::ready(end))
    }
}

/// Never finishes its first update.
struct Stuck;

impl StreamWatch<u32, u32> for Stuck {
    fn update(&mut self, _: u32) -> BoxFuture<'_, Result<u32>> {
        Box::pin(std::future::pending())
    }
}

/// Needs some time for each update, for example to save it.
struct Slow;

impl StreamWatch<u32, u32> for Slow {
    fn update(&mut self, update: u32) -> BoxFuture<'_, Result<u32>> {
        Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(1)).await;
            Ok(update)
        })
    }
}

/// Refuses each update.
struct Refuse;

impl StreamWatch<u32, u32> for Refuse {
    fn update(&mut self, _: u32) -> BoxFuture<'_, Result<u32>> {
        Box::pin(std::future::ready(Err(failure())))
    }
}

#[tokio::test]
async fn a_watch_that_never_answers_can_be_stopped() {
    for by_reader in [true, false] {
        let log = Log::default();
        let mut stream = numbers(3)
            .watch(Ends(Arc::clone(&log), "in"))
            .watch(Stuck)
            .watch(Ends(Arc::clone(&log), "out"));
        let early = tokio::time::timeout(Duration::from_millis(5), stream.next()).await;
        assert!(early.is_err());
        if by_reader {
            within(stream.close()).await.unwrap();
        } else {
            let stop = stream.stop_token().clone();
            let task = tokio::spawn(async move { stream.finish().await });
            tokio::time::sleep(Duration::from_millis(5)).await;
            stop.stop("time is up");
            let error = within(task).await.unwrap().unwrap_err();
            assert_eq!(error.kind(), ErrorKind::Cancelled);
        }
        assert_eq!(lines(&log), ["in Cancelled", "out Cancelled"]);
    }
}

/// An inner watch for traces must know what went wrong, not only that something stopped the stream.
#[tokio::test]
async fn an_inner_watch_finds_the_error_of_an_outer_layer() {
    let log = Log::default();
    let inner = numbers(3).watch(Ends(Arc::clone(&log), "in"));
    let opened: Numbers = ResponseStream::from_future(async { Ok(inner) });
    let mut stream = opened.watch(Refuse).watch(Ends(Arc::clone(&log), "out"));
    let error = within(stream.next()).await.unwrap().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    let expected = [
        "in Cancelled because InvalidValue refused",
        "out InvalidValue",
    ];
    assert_eq!(lines(&log), expected);
}

#[tokio::test]
async fn a_token_of_a_whole_program_keeps_nothing_of_streams_that_ended() {
    let program = StopToken::new();
    let kept = Arc::new(());
    for _ in 0..50 {
        let mut stream = numbers(2);
        stream.follow(&program);
        let kept = Arc::clone(&kept);
        // Each task has a waker of its own. A waker that stays in the token keeps the whole task in memory.
        let waker = std::task::Waker::from(Arc::new(Kept(kept)));
        let mut context = std::task::Context::from_waker(&waker);
        while let std::task::Poll::Ready(Some(_)) = stream.poll_next_unpin(&mut context) {}
        let mut stream = numbers(2);
        stream.follow(&program);
        assert!(stream.poll_next_unpin(&mut context).is_ready());
    }
    assert_eq!(Arc::strong_count(&kept), 1);
}

struct Kept(#[expect(dead_code, reason = "only its drop counts")] Arc<()>);

#[expect(
    clippy::manual_noop_waker,
    reason = "the test counts the copies of the waker"
)]
impl std::task::Wake for Kept {
    fn wake(self: Arc<Self>) {}
}

#[tokio::test]
async fn a_stream_that_is_closed_before_its_first_read_never_starts() {
    let log = Log::default();
    let started = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&started);
    let done = Arc::clone(&log);
    let mut stream: Numbers = ResponseStream::generate(move |_| async move {
        count.fetch_add(1, Ordering::SeqCst);
        Ok(1)
    });
    stream = stream.cleanup(async move {
        done.lock().unwrap().push("cleanup".to_owned());
        Ok(())
    });
    within(stream.close()).await.unwrap();
    assert_eq!(started.load(Ordering::SeqCst), 0);
    assert_eq!(lines(&log), ["cleanup"]);
    let count = Arc::clone(&started);
    let mut stream: Numbers = ResponseStream::from_future(async move {
        count.fetch_add(1, Ordering::SeqCst);
        std::future::pending().await
    });
    within(stream.close()).await.unwrap();
    assert_eq!(started.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn close_goes_through_all_layers_from_the_inside_to_the_outside() {
    let log = Log::default();
    let mut stream = numbers(9)
        .watch(Ends(Arc::clone(&log), "a"))
        .scope(|| ())
        .convert(|number| number, |answer| answer)
        .watch(Ends(Arc::clone(&log), "b"))
        .expand(|number| Ok([number, number]), |_, answer| Ok(answer))
        .watch(Ends(Arc::clone(&log), "c"));
    within(stream.next()).await.unwrap().unwrap();
    within(stream.close()).await.unwrap();
    assert!(within(stream.next()).await.is_none());
    assert_eq!(lines(&log), ["a Cancelled", "b Cancelled", "c Cancelled"]);
}

/// A function that ends in order can still send what is finished. The layers do not lose it.
#[tokio::test]
async fn updates_after_a_stop_go_through_each_layer() {
    let stop = StopToken::new();
    let own = stop.clone();
    let stream: Numbers = ResponseStream::generate_with(stop.clone(), |out| async move {
        out.send(1).await;
        own.stopped().await;
        out.send(2).await;
        out.send(3).await;
        Ok(6)
    });
    let mut stream = stream
        .watch(Slow)
        .map_updates(|number| number * 10)
        .expand(|number| Ok([number, number + 1]), |_, answer| Ok(answer));
    assert_eq!(within(stream.next()).await.unwrap().unwrap(), 10);
    stop.stop("enough");
    let mut rest = Vec::new();
    while let Some(update) = within(stream.next()).await {
        rest.push(update.unwrap());
    }
    assert_eq!(rest, [11, 20, 21, 30, 31]);
    assert_eq!(stream.finish().await.unwrap(), 6);
}

#[tokio::test]
async fn one_of_several_tokens_is_enough_to_stop() {
    for number in 0..3 {
        let tokens = [StopToken::new(), StopToken::new(), StopToken::new()];
        let mut stream: Numbers = ResponseStream::generate(|_| std::future::pending());
        for token in &tokens {
            stream.follow(token);
        }
        let task = tokio::spawn(stream.finish());
        tokio::time::sleep(Duration::from_millis(5)).await;
        tokens[number].stop(format!("token {number}").as_str());
        let error = within(task).await.unwrap().unwrap_err();
        assert!(error.to_string().contains(&format!("token {number}")));
        assert!(
            tokens
                .iter()
                .enumerate()
                .all(|(place, token)| token.is_stopped() == (place == number))
        );
    }
}

#[tokio::test]
async fn a_token_that_stops_after_the_answer_changes_nothing() {
    let program = StopToken::new();
    let mut stream = numbers(1);
    stream.follow(&program);
    within(stream.next()).await.unwrap().unwrap();
    assert!(within(stream.next()).await.is_none());
    program.stop("late");
    within(stream.close()).await.unwrap();
    assert_eq!(stream.finish().await.unwrap(), 1);
}

/// A watch can put an answer in place of an error. The layers outside of it see a good end.
#[tokio::test]
async fn a_watch_can_repair_an_error() {
    struct Repair;
    impl StreamWatch<u32, u32> for Repair {
        fn end(&mut self, end: Result<u32>) -> BoxFuture<'_, Result<u32>> {
            Box::pin(std::future::ready(Ok(end.unwrap_or(7))))
        }
    }
    let log = Log::default();
    let stream = Numbers::from_error(failure())
        .watch(Repair)
        .watch(Ends(Arc::clone(&log), "out"));
    assert_eq!(within(stream.finish()).await.unwrap(), 7);
    assert_eq!(lines(&log), ["out ok 7"]);
}

/// The time for one update does not grow with the length of the stream.
#[tokio::test]
async fn a_long_stream_with_many_layers_loses_nothing() {
    let mut stream = numbers(100_000);
    for _ in 0..10 {
        stream = stream.map_updates(|number| number);
    }
    let mut stream = stream.hold(|_| Ok(()));
    let mut sum = 0_u64;
    while let Some(update) = within(stream.next()).await {
        sum += u64::from(update.unwrap());
    }
    assert_eq!(sum, 5_000_050_000);
}

#[tokio::test]
async fn a_reader_that_gives_up_a_wait_loses_no_update() {
    let mut stream: Numbers = ResponseStream::generate(|out| async move {
        for number in 1..=20 {
            tokio::time::sleep(Duration::from_millis(1)).await;
            out.send(number).await;
        }
        Ok(0)
    });
    let mut all = Vec::new();
    loop {
        match tokio::time::timeout(Duration::from_micros(300), stream.next()).await {
            Err(_) => {}
            Ok(Some(update)) => all.push(update.unwrap()),
            Ok(None) => break,
        }
    }
    assert_eq!(all, (1..=20).collect::<Vec<_>>());
}

#[tokio::test]
async fn a_failed_check_of_a_held_stream_reaches_only_the_layers_outside() {
    let log = Log::default();
    let mut stream = numbers(2)
        .watch(Ends(Arc::clone(&log), "in"))
        .hold(|_| Err(failure()))
        .hold_and_change(|_| async { panic!("nothing to change") }, |_| Vec::new())
        .watch(Ends(Arc::clone(&log), "out"));
    let error = within(stream.next()).await.unwrap().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(stream.next().await.is_none());
    assert_eq!(lines(&log), ["in ok 2", "out InvalidValue"]);
}

#[tokio::test]
async fn a_layer_around_a_finished_stream_sees_its_end() {
    let log = Log::default();
    let mut stream = numbers(1);
    within(stream.next()).await.unwrap().unwrap();
    assert!(stream.next().await.is_none());
    let stream = stream.watch(Ends(Arc::clone(&log), "good"));
    assert_eq!(within(stream.finish()).await.unwrap(), 1);

    let mut stream = Numbers::from_error(failure());
    within(stream.next()).await.unwrap().unwrap_err();
    let stream = stream.watch(Ends(Arc::clone(&log), "bad"));
    within(stream.finish()).await.unwrap_err();
    assert_eq!(lines(&log), ["good ok 1", "bad InvalidValue"]);
}

/// `close` reports no error of the kind `Cancelled`. So a cleanup that was stopped itself needs a line in the log.
#[test]
fn a_cleanup_that_was_stopped_leaves_a_trace() {
    let stopped = Error::new(ErrorKind::Cancelled, "the storage was stopped");
    let mut stream = numbers(2).cleanup(std::future::ready(Err(stopped.clone())));
    let (end, warnings) = warnings_of(async {
        stream.next().await.unwrap().unwrap();
        within(stream.close()).await
    });
    end.unwrap();
    assert_eq!(warnings, 1);

    let stream = numbers(2).cleanup(std::future::ready(Err(stopped.clone())));
    let (end, warnings) = warnings_of(within(stream.finish()));
    assert!(end.unwrap_err().is_same(&stopped));
    assert_eq!(warnings, 0);
}
