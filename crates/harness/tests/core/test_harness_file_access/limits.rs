//! A search ends in time, whatever the pattern is.

use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_framework_harness::files::{
    FileError, FileQuery, FileStore, SearchLimits, SearchPattern,
};

use super::{disk, memory};
use crate::logs::logs_of;
use crate::stores::{Call, Changed, PlainStore, shared, write};

fn timed_out<T>(result: Result<T, FileError>) {
    let Err(FileError::TimedOut(text)) = result else {
        panic!("The search did not stop.");
    };
    assert!(text.contains("did not complete within 0.01 seconds"));
}

#[tokio::test]
async fn test_run_search_with_timeout_raises_value_error() {
    let time = Duration::from_millis(10);
    let limits = SearchLimits {
        time,
        ..SearchLimits::default()
    };
    let query = FileQuery::new("", "x").with_limits(limits);
    for slow in [Call::List, Call::Read] {
        let store = Changed::asking(memory(), move |call, _| async move {
            if call == slow {
                tokio::time::sleep(Duration::from_secs(20)).await;
            }
            Ok(())
        });
        write(&*store, "a.txt", "x").await;
        timed_out(store.search(&query).await);
    }
    // The scan ends itself, because nobody can stop its thread.
    let pattern = SearchPattern::new("x", time).unwrap();
    std::thread::sleep(time);
    timed_out(pattern.scan("a.txt", "x"));
}

/// The pattern needs very many steps in Python, so the search stops there after its time. Our patterns need one step for each letter,
/// so there is a result.
async fn is_bounded(store: &dyn FileStore) {
    let trap = format!("{}!", "a".repeat(26));
    write(store, "trap.txt", &trap).await;
    let long = format!("{}!", "a".repeat(20_000));
    write(store, "long.txt", &long).await;
    let start = Instant::now();
    let mut longest_pause = Duration::ZERO;
    let heart = async {
        let mut last = Instant::now();
        loop {
            tokio::time::sleep(Duration::from_millis(1)).await;
            longest_pause = longest_pause.max(last.elapsed());
            last = Instant::now();
        }
    };
    let query = FileQuery::new("", "(a|a)*$");
    let results = tokio::select! {
        results = store.search(&query) => results.unwrap(),
        () = heart => unreachable!("the heart never stops"),
    };
    assert_eq!(results.len(), 2);
    assert!(start.elapsed() < Duration::from_secs(5));
    // Other work of the thread went on.
    assert!(longest_pause < Duration::from_secs(1));
}

#[tokio::test]
async fn test_in_memory_store_search_bounds_catastrophic_backtracking() {
    is_bounded(&*memory()).await;
}

#[tokio::test]
async fn test_filesystem_store_search_bounds_catastrophic_backtracking() {
    let (_folder, store) = disk();
    is_bounded(&store).await;
}

#[tokio::test]
async fn test_base_search_pipeline_bounds_catastrophic_backtracking() {
    is_bounded(&PlainStore::default()).await;
}

/// The number of times that a search gave files to another thread.
fn batches(logs: &[String]) -> usize {
    let scans = logs.iter().filter(|line| line.contains("Scanning"));
    scans.count()
}

#[tokio::test]
async fn test_base_search_flushes_on_candidate_count_when_files_are_empty() {
    let store = PlainStore::default();
    for number in 0..6 {
        write(&store, &format!("f{number}.txt"), "").await;
    }
    let limits = SearchLimits {
        batch_files: 2,
        ..SearchLimits::default()
    };
    let query = FileQuery::new("", "needle").recursive().with_limits(limits);
    let (results, logs) = logs_of(store.search(&query)).await;
    assert_eq!(results.unwrap(), []);
    assert_eq!(batches(&logs), 3);
}

#[tokio::test]
async fn test_base_search_batches_its_scans_without_changing_results() {
    let store: Arc<dyn FileStore> = shared(&Arc::new(PlainStore::default()));
    for number in 0..12 {
        let text = format!("alpha {number}\r\nneedle here\r\ngamma\n");
        write(&*store, &format!("f{number}.txt"), &text).await;
    }
    let query = FileQuery::new("", "needle here").recursive();
    let (one, logs) = logs_of(store.search(&query)).await;
    assert_eq!(batches(&logs), 1);
    let limits = SearchLimits {
        batch_bytes: 1,
        ..SearchLimits::default()
    };
    let query = query.with_limits(limits);
    let (many, logs) = logs_of(store.search(&query)).await;
    assert_eq!(batches(&logs), 12);
    let many = many.unwrap();
    assert_eq!(one.unwrap(), many);
    assert_eq!(many.len(), 12);
    for line in many.iter().flat_map(|result| &result.matching_lines) {
        assert_eq!((line.line_number, &*line.line), (2, "needle here\r\n"));
    }
}
