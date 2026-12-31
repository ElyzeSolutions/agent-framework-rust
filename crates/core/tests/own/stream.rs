//! A stream runs only while somebody reads it, and it can always be stopped.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{BoxFuture, ResponseStream, StopToken, StreamWatch};

type Numbers = ResponseStream<u32, u32>;

/// Sends 1, 2, 3 and answers with the sum. `steps` counts how far the function came.
fn numbers(steps: &Arc<AtomicUsize>) -> Numbers {
    let steps = Arc::clone(steps);
    ResponseStream::generate(|out| async move {
        let mut sum = 0;
        for number in 1..=3 {
            steps.fetch_add(1, Ordering::SeqCst);
            out.send(number).await;
            sum += number;
        }
        Ok(sum)
    })
}

async fn read_all(stream: &mut Numbers) -> Vec<u32> {
    let mut all = Vec::new();
    while let Some(update) = stream.next().await {
        all.push(update.unwrap());
    }
    all
}

#[tokio::test]
async fn both_ways_of_reading_give_the_same_answer() {
    let steps = Arc::default();
    let mut stream = numbers(&steps);
    assert_eq!(
        steps.load(Ordering::SeqCst),
        0,
        "nothing starts before the first read"
    );
    assert_eq!(read_all(&mut stream).await, [1, 2, 3]);
    assert_eq!(stream.finish().await.unwrap(), 6);
    assert_eq!(numbers(&steps).finish().await.unwrap(), 6);
}

#[tokio::test]
async fn a_slow_reader_slows_the_function() {
    let steps = Arc::default();
    let mut stream = numbers(&steps);
    assert_eq!(stream.next().await.unwrap().unwrap(), 1);
    tokio::time::sleep(Duration::from_millis(5)).await;
    assert_eq!(
        steps.load(Ordering::SeqCst),
        1,
        "the second number waits for the reader"
    );
}

#[tokio::test]
async fn several_senders_share_one_stream() {
    let stream: Numbers = ResponseStream::generate(|out| async move {
        let sends = (1..=20).map(|number| {
            let out = out.clone();
            async move { out.send(number).await }
        });
        futures_util::future::join_all(sends).await;
        Ok(0)
    });
    let mut stream = stream;
    let mut all = read_all(&mut stream).await;
    all.sort_unstable();
    assert_eq!(all, (1..=20).collect::<Vec<_>>());
}

/// The timer is in another task than the reader, so it cannot wake the reader by chance.
async fn within_a_second<T: Send + 'static>(work: impl Future<Output = T> + Send + 'static) -> T {
    let mut work = tokio::spawn(work);
    let end = tokio::time::timeout(Duration::from_secs(1), &mut work).await;
    work.abort();
    end.expect("nobody woke the task").unwrap()
}

#[tokio::test]
async fn a_sender_in_another_task_wakes_the_reader() {
    let stream: Numbers = ResponseStream::generate(|out| async move {
        let sends = (1..=3).map(|number| {
            let out = out.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(1)).await;
                out.send(number).await;
                out.send(number * 10).await;
            })
        });
        futures_util::future::join_all(sends).await;
        Ok(0)
    });
    let read = async move {
        let mut stream = stream;
        read_all(&mut stream).await
    };
    let mut all = within_a_second(read).await;
    all.sort_unstable();
    assert_eq!(all, [1, 2, 3, 10, 20, 30]);
}

#[tokio::test]
async fn a_sender_in_another_task_ends_when_nobody_reads() {
    for is_stopped in [false, true] {
        let (tell, told) = tokio::sync::oneshot::channel();
        let mut stream: Numbers = ResponseStream::generate(|out| async move {
            tokio::spawn(async move {
                let mut number = 0;
                while !out.is_closed() {
                    number += 1;
                    out.send(number).await;
                }
                tell.send(number).unwrap();
            });
            std::future::pending().await
        });
        assert_eq!(stream.next().await.unwrap().unwrap(), 1);
        if is_stopped {
            stream.close().await.unwrap();
            assert!((1..=2).contains(&within_a_second(told).await.unwrap()));
        } else {
            drop(stream);
            assert!((1..=2).contains(&within_a_second(told).await.unwrap()));
        }
    }
    // The function ended, and the task that it left behind sends one more.
    let (tell, told) = tokio::sync::oneshot::channel();
    let stream: Numbers = ResponseStream::generate(|out| async move {
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(5)).await;
            out.send(1).await;
            tell.send(()).unwrap();
        });
        Ok(7)
    });
    assert_eq!(stream.finish().await.unwrap(), 7);
    within_a_second(told).await.unwrap();
}

/// Tells when it is dropped.
struct Guard(Arc<AtomicUsize>);

impl Drop for Guard {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

/// Sends one number and then waits for ever.
fn endless(dropped: &Arc<AtomicUsize>) -> Numbers {
    let guard = Guard(Arc::clone(dropped));
    ResponseStream::generate(|out| async move {
        let _guard = guard;
        out.send(1).await;
        std::future::pending().await
    })
}

#[tokio::test]
async fn a_dropped_stream_drops_the_work() {
    let dropped = Arc::default();
    let mut stream = endless(&dropped);
    stream.next().await.unwrap().unwrap();
    assert_eq!(dropped.load(Ordering::SeqCst), 0);
    drop(stream);
    assert_eq!(dropped.load(Ordering::SeqCst), 1);
}

/// Writes down what it sees.
struct Log(Arc<Mutex<Vec<String>>>, &'static str);

impl StreamWatch<u32, u32> for Log {
    fn update(&mut self, update: u32) -> BoxFuture<'_, Result<u32>> {
        self.0.lock().unwrap().push(format!("{} {update}", self.1));
        Box::pin(async move { Ok(update * 10) })
    }

    fn end(&mut self, end: Result<u32>) -> BoxFuture<'_, Result<u32>> {
        let text = match &end {
            Ok(answer) => format!("{} end {answer}", self.1),
            Err(error) => format!("{} error {:?}", self.1, error.kind()),
        };
        self.0.lock().unwrap().push(text);
        Box::pin(async move { end.map(|answer| answer + 1) })
    }
}

#[tokio::test]
async fn watches_see_updates_and_the_end_from_the_inside_to_the_outside() {
    let log = Arc::default();
    let stream = numbers(&Arc::default());
    let stream = stream
        .watch(Log(Arc::clone(&log), "in"))
        .watch(Log(Arc::clone(&log), "out"));
    let mut stream = stream;
    assert_eq!(read_all(&mut stream).await, [100, 200, 300]);
    assert_eq!(stream.finish().await.unwrap(), 8);
    let expected = [
        "in 1",
        "out 10",
        "in 2",
        "out 20",
        "in 3",
        "out 30",
        "in end 6",
        "out end 7",
    ];
    assert_eq!(*log.lock().unwrap(), expected);
}

#[tokio::test]
async fn close_stops_the_work_and_each_watch_sees_the_end() {
    let (log, dropped) = (Arc::default(), Arc::default());
    let mut stream = endless(&dropped).watch(Log(Arc::clone(&log), "watch"));
    stream.next().await.unwrap().unwrap();
    stream.close().await.unwrap();
    stream.close().await.unwrap();
    assert_eq!(dropped.load(Ordering::SeqCst), 1);
    assert_eq!(*log.lock().unwrap(), ["watch 1", "watch error Cancelled"]);
    assert_eq!(
        stream.finish().await.unwrap_err().kind(),
        ErrorKind::Cancelled
    );
}

#[tokio::test]
async fn a_token_from_outside_stops_a_stream_that_waits() {
    let stop = StopToken::new();
    let mut stream = endless(&Arc::default());
    stream.follow(&stop);
    stream.next().await.unwrap().unwrap();
    let wait = tokio::spawn(stream.finish());
    tokio::time::sleep(Duration::from_millis(5)).await;
    stop.stop("the person pressed stop");
    let error = wait.await.unwrap().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    assert!(error.to_string().contains("the person pressed stop"));
}

#[tokio::test]
async fn a_stream_that_is_held_back_shows_nothing_when_the_check_fails() {
    let refuse = |answer: &u32| Err(Error::new(ErrorKind::InvalidValue, format!("no {answer}")));
    let mut stream = numbers(&Arc::default()).hold(refuse);
    let first = stream.next().await.unwrap();
    assert_eq!(first.unwrap_err().to_string(), "no 6");
    assert!(stream.next().await.is_none());

    let mut stream = numbers(&Arc::default()).hold(|_| Ok(()));
    assert_eq!(read_all(&mut stream).await, [1, 2, 3]);
}

#[tokio::test]
async fn an_error_reaches_the_reader_and_stays() {
    let mut stream: Numbers = ResponseStream::generate(|out| async move {
        out.send(1).await;
        Err(Error::new(ErrorKind::ChatClient, "broken"))
    });
    assert_eq!(stream.next().await.unwrap().unwrap(), 1);
    assert_eq!(
        stream.next().await.unwrap().unwrap_err().to_string(),
        "broken"
    );
    assert!(stream.next().await.is_none());
    assert_eq!(stream.finish().await.unwrap_err().to_string(), "broken");
}

#[tokio::test]
async fn a_stream_that_another_call_opens_waits_for_the_first_read() {
    let opened = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&opened);
    let stream: Numbers = ResponseStream::from_future(async move {
        count.fetch_add(1, Ordering::SeqCst);
        Ok(numbers(&Arc::default()))
    });
    assert_eq!(opened.load(Ordering::SeqCst), 0);
    let words = stream.convert(|number| number.to_string(), |sum| format!("sum {sum}"));
    assert_eq!(words.finish().await.unwrap(), "sum 6");
    assert_eq!(opened.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn an_inner_watch_sees_the_end_when_an_outer_one_refuses_an_update() {
    let (log, dropped) = (Arc::default(), Arc::default());
    let stream = endless(&dropped).watch(Log(Arc::clone(&log), "in"));
    let refused = Error::new(ErrorKind::InvalidValue, "refused");
    let change = move |_| -> Result<Option<u32>> { Err(refused.clone()) };
    let mut stream = stream.expand(change, |_, sum| Ok(sum));
    let error = stream.next().await.unwrap().unwrap_err();
    assert_eq!(error.to_string(), "refused");
    assert_eq!(dropped.load(Ordering::SeqCst), 1);
    assert_eq!(*log.lock().unwrap(), ["in 1", "in error Cancelled"]);
}

#[tokio::test]
async fn an_answer_that_is_read_already_can_still_change_its_type() {
    let mut stream = numbers(&Arc::default());
    read_all(&mut stream).await;
    let mut words = stream
        .scope(|| ())
        .convert(|n| n.to_string(), |sum| format!("sum {sum}"));
    assert!(words.next().await.is_none());
    assert_eq!(words.finish().await.unwrap(), "sum 6");

    let mut stream = Numbers::from_error(Error::new(ErrorKind::ChatClient, "broken"));
    stream.next().await.unwrap().unwrap_err();
    let words = stream.convert(|n| n.to_string(), |sum| sum);
    assert_eq!(words.finish().await.unwrap_err().to_string(), "broken");
}

/// Else a watch that saves the answer would save one that the reader refused.
#[tokio::test]
async fn a_ready_answer_that_is_closed_early_is_no_answer() {
    let log = Arc::default();
    let stream = Numbers::from_response_with(6, |_| vec![1, 2, 3]);
    let mut stream = stream.watch(Log(Arc::clone(&log), "watch"));
    stream.next().await.unwrap().unwrap();
    stream.close().await.unwrap();
    assert_eq!(*log.lock().unwrap(), ["watch 1", "watch error Cancelled"]);
}

#[tokio::test]
async fn a_change_of_a_held_answer_can_be_stopped() {
    let stream = numbers(&Arc::default());
    let mut stream = stream.hold_and_change(|_| std::future::pending(), |sum| vec![*sum]);
    let early = tokio::time::timeout(Duration::from_millis(5), stream.next()).await;
    assert!(early.is_err());
    let close = tokio::time::timeout(Duration::from_secs(5), stream.close());
    close.await.unwrap().unwrap();
    let error = stream.finish().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
}

#[tokio::test]
async fn updates_that_were_held_back_can_be_stopped() {
    // After the first update, and after the last one: a stopped stream never gives an answer.
    for (read, changes) in [(1, false), (1, true), (3, false), (3, true)] {
        let stream = numbers(&Arc::default());
        let mut stream = if changes {
            stream.hold_and_change(|_| async { Ok(None) }, |sum| vec![*sum])
        } else {
            stream.hold(|_| Ok(()))
        };
        for number in 1..=read {
            assert_eq!(stream.next().await.unwrap().unwrap(), number);
        }
        stream.stop_token().stop("the person pressed stop");
        let error = stream.next().await.unwrap().unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Cancelled);
        assert!(stream.finish().await.is_err());
    }
}

#[tokio::test]
async fn a_cleanup_after_a_stop_of_the_program_does_not_hide_the_stop() {
    for by_reader in [true, false] {
        let failure = Error::new(ErrorKind::Storage, "not saved");
        let mut stream = endless(&Arc::default()).cleanup(async move { Err(failure) });
        stream.next().await.unwrap().unwrap();
        if by_reader {
            assert_eq!(stream.close().await.unwrap_err().to_string(), "not saved");
        } else {
            stream.stop_token().stop("the program ends");
            let error = stream.next().await.unwrap().unwrap_err();
            assert_eq!(error.kind(), ErrorKind::Cancelled);
        }
    }
}

#[tokio::test]
async fn a_look_at_the_first_part_takes_nothing_from_the_reader() {
    let steps = Arc::default();
    let mut stream = numbers(&steps);
    stream.ready().await.unwrap();
    stream.ready().await.unwrap();
    assert_eq!(steps.load(Ordering::SeqCst), 1, "only the first part ran");
    assert_eq!(read_all(&mut stream).await, [1, 2, 3]);
    assert_eq!(stream.finish().await.unwrap(), 6);

    let mut stream = numbers(&steps);
    stream.ready().await.unwrap();
    let mut stream = stream.convert(|number| number * 10, |sum| sum * 10);
    assert_eq!(read_all(&mut stream).await, [10, 20, 30]);
    assert_eq!(stream.finish().await.unwrap(), 60);
}

#[tokio::test]
async fn a_look_at_the_first_part_shows_a_refused_request() {
    let mut stream = Numbers::from_error(Error::new(ErrorKind::ChatClient, "refused"));
    assert!(stream.ready().await.is_err());
    assert!(stream.finish().await.is_err());

    // An answer without updates is complete after the look. It stays in the stream.
    for is_converted in [false, true] {
        let mut stream = Numbers::generate(|_| async { Ok(5) });
        stream.ready().await.unwrap();
        if is_converted {
            stream = stream.convert(|number| number, |sum| sum + 1);
        }
        let expected = if is_converted { 6 } else { 5 };
        assert_eq!(stream.finish().await.unwrap(), expected);
    }
}

/// A program reads a stream without another crate. This module has no `StreamExt`.
mod without_another_crate {
    use std::sync::Arc;

    use super::numbers;

    #[tokio::test]
    async fn a_stream_has_its_own_next() {
        let mut stream = numbers(&Arc::default());
        let mut all = Vec::new();
        while let Some(update) = stream.next().await {
            all.push(update.unwrap());
        }
        assert_eq!(all, [1, 2, 3]);
        assert!(stream.next().await.is_none(), "the end stays the end");
        assert_eq!(stream.finish().await.unwrap(), 6);
    }
}
