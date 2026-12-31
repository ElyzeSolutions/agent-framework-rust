//! The tools that find and read lines.

use agent_framework_core::Turn;
use agent_framework_harness::files::MemoryFileStore;
use serde_json::{Value, json};
use std::sync::Arc;

use super::{memory, tools};
use crate::stores::{shared, text, write};
use crate::support::{call, call_json};

/// A store with the file `a.txt`, and the tools for it.
async fn with(content: &str) -> (Arc<MemoryFileStore>, Turn) {
    let store = memory();
    write(&*store, "a.txt", content).await;
    let turn = tools(shared(&store)).await;
    (store, turn)
}

/// The lines that match.
async fn grep(turn: &Turn, pattern: &str) -> Vec<Value> {
    let arguments = json!({"regex_pattern": pattern, "glob_pattern": "a.txt"});
    let results = call_json(turn, "file_access_grep", arguments).await;
    results[0]["matching_lines"].as_array().unwrap().clone()
}

async fn read_lines(turn: &Turn, start: &Value, end: &Value) -> String {
    let arguments = json!({"file_name": "a.txt", "start_line": start, "end_line": end});
    call(turn, "file_access_read_lines", arguments).await
}

async fn edit(turn: &Turn, number: &Value, line: &str) -> String {
    let edits = json!([{"line_number": number, "new_line": line}]);
    let arguments = json!({"file_name": "a.txt", "edits": edits});
    call(turn, "file_access_replace_lines", arguments).await
}

fn numbers(lines: &[Value]) -> Vec<&Value> {
    lines.iter().map(|line| &line["line_number"]).collect()
}

#[tokio::test]
async fn test_file_access_read_lines() {
    let (store, turn) = with("one\ntwo\nthree\n").await;
    let none = Value::Null;
    let some = read_lines(&turn, &json!(2), &json!(3)).await;
    assert_eq!(some, "2\ttwo\n3\tthree\n");
    let start = json!({"file_name": "a.txt", "start_line": 1});
    let all = call(&turn, "file_access_read_lines", start).await;
    assert_eq!(all, "1\tone\n2\ttwo\n3\tthree\n4\t");
    assert_eq!(read_lines(&turn, &json!(1), &json!(999)).await, all);

    write(&*store, "a.txt", "alpha\r\nbeta\r\n").await;
    let first = read_lines(&turn, &json!(1), &json!(1)).await;
    assert_eq!(first, "1\talpha\r\n");

    write(&*store, "a.txt", "one\ntwo\n").await;
    let bad = [
        (json!(0), &none, "start_line must be a positive integer"),
        (json!(9), &none, "start_line 9 is out of range"),
        (json!(2), &json!(1), "must not be less than start_line"),
    ];
    for (start, end, words) in bad {
        assert!(read_lines(&turn, &start, end).await.contains(words));
    }
    let missing = json!({"file_name": "missing.txt", "start_line": 1});
    let answer = call(&turn, "file_access_read_lines", missing).await;
    assert_eq!(answer, "File 'missing.txt' not found.");
}

#[tokio::test]
async fn test_file_access_read_lines_shows_grep_line_numbers() {
    let (store, turn) = with("a\n\nc\n").await;
    let blank = grep(&turn, "^$").await;
    assert_eq!(numbers(&blank), [2, 4]);
    for (number, line) in [(json!(2), "2\t\n"), (json!(4), "4\t")] {
        assert_eq!(read_lines(&turn, &number, &number).await, line);
    }
    let answer = edit(&turn, &json!(4), "d\n").await;
    assert!(!answer.contains("out of range"));
    assert_eq!(text(&*store, "a.txt").await, "a\n\nc\nd\n");
}

#[tokio::test]
async fn test_file_access_read_lines_round_trips_into_replace_lines() {
    let (store, turn) = with("alpha\r\nbeta\r\n").await;
    let shown = read_lines(&turn, &json!(2), &json!(2)).await;
    assert_eq!(shown, "2\tbeta\r\n");
    let line = shown.strip_prefix("2\t").unwrap().to_uppercase();
    edit(&turn, &json!(2), &line).await;
    assert_eq!(text(&*store, "a.txt").await, "alpha\r\nBETA\r\n");
}

#[tokio::test]
async fn test_file_access_grep_reports_lines_verbatim() {
    let (store, turn) = with("alpha\r\nbeta\r\n").await;
    let lines = grep(&turn, "beta").await;
    assert_eq!(lines, [json!({"line_number": 2, "line": "beta\r\n"})]);
    let line = lines[0]["line"].as_str().unwrap().to_uppercase();
    edit(&turn, &lines[0]["line_number"], &line).await;
    assert_eq!(text(&*store, "a.txt").await, "alpha\r\nBETA\r\n");
}

#[tokio::test]
async fn test_file_access_grep_end_anchored_pattern_matches_crlf_line() {
    let (_store, turn) = with("alpha\r\nbeta match\r\n").await;
    let lines = grep(&turn, "match$").await;
    let line = json!({"line_number": 2, "line": "beta match\r\n"});
    assert_eq!(lines, [line]);
}

#[tokio::test]
async fn test_file_access_grep_snippet_is_anchored_at_the_match() {
    // The first line is so long that the snippet does not start at the start of the file.
    let first = format!("{}\r\n", "x".repeat(60));
    let content = format!("{first}needle\r\n");
    let (_store, turn) = with(&content).await;
    let arguments = json!({"regex_pattern": "needle"});
    let results = call_json(&turn, "file_access_grep", arguments).await;
    assert_eq!(results[0]["snippet"], content[first.len() - 50..]);
}

#[tokio::test]
async fn test_file_access_grep_line_numbers_are_editable() {
    let (store, turn) = with("a\n\nc\n").await;
    let blank = grep(&turn, "^$").await;
    assert_eq!(numbers(&blank), [2, 4]);
    edit(&turn, &blank[0]["line_number"], "b\n").await;
    assert_eq!(text(&*store, "a.txt").await, "a\nb\nc\n");

    write(&*store, "a.txt", "a\nb\n").await;
    let blank = grep(&turn, "^$").await;
    assert_eq!(numbers(&blank), [3]);
    let answer = edit(&turn, &blank[0]["line_number"], "c\n").await;
    assert!(!answer.contains("out of range"));
    assert_eq!(text(&*store, "a.txt").await, "a\nb\nc\n");
}

#[tokio::test]
async fn test_grep_matches_a_lone_carriage_return_as_content() {
    let (_store, turn) = with("alpha\r").await;
    let lines = grep(&turn, r"alpha\r$").await;
    assert_eq!(numbers(&lines), [1]);
}
