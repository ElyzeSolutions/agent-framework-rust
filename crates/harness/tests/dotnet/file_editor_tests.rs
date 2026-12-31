use std::sync::Arc;

use agent_framework_core::Session;
use agent_framework_harness::FileAccessProvider;
use agent_framework_harness::files::{MemoryFileStore, line_range, split_lines};
use serde_json::json;

use crate::stores::{shared, text, write};
use crate::support::{call, turn};

/// An empty text is at each place, so nobody knows what to replace.
#[tokio::test]
async fn apply_replace_empty_old_string_throws() {
    let store = shared(&Arc::new(MemoryFileStore::new()));
    write(&*store, "a.txt", "content").await;
    let provider = FileAccessProvider::new(Arc::clone(&store));
    let turn = turn(&provider, &Session::new()).await;
    for all in [false, true] {
        let change =
            json!({"file_name": "a.txt", "old_string": "", "new_string": "x", "replace_all": all});
        let answer = call(&turn, "file_access_replace", change).await;
        assert!(answer.contains("must not be empty"), "{answer}");
        assert_eq!(text(&*store, "a.txt").await, "content");
    }
}

#[test]
fn split_lines_keep_ends_concatenation_round_trips_the_content() {
    let content = "alpha\r\nbeta\ngamma\rdelta";
    assert_eq!(split_lines(content).collect::<String>(), content);
}

#[test]
fn slice_lines_invalid_range_throws() {
    for (start, end) in [(0, None), (-1, None), (1, Some(0)), (3, Some(2)), (4, None)] {
        let lines = line_range("one\ntwo\nthree", start, end);
        assert!(lines.is_err(), "{start} to {end:?}");
    }
}
