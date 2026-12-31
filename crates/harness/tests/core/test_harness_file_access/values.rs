//! Paths, patterns, lines and the values of a search.

use std::time::Duration;

use agent_framework_harness::files::{
    FileMatch, FileQuery, FileSearchResult, FileStore, SearchPattern, WriteMode, line_range,
    normal_directory, normal_file, split_lines,
};
use serde_json::json;

use super::memory;
use crate::stores::{found, refused};

#[test]
fn test_normalize_relative_path_collapses_and_validates() {
    let good = [
        ("foo/bar.txt", "foo/bar.txt"),
        ("foo\\bar.txt", "foo/bar.txt"),
        ("foo//bar.txt", "foo/bar.txt"),
        // Python takes the spaces away, and then it reads another file than the one with this name. .NET keeps them too.
        ("  foo/bar.txt  ", "  foo/bar.txt  "),
    ];
    for (path, normal) in good {
        assert_eq!(normal_file(path).unwrap(), normal);
    }
    for (path, normal) in [("", ""), ("   ", ""), ("sub/", "sub"), ("sub\\", "sub")] {
        assert_eq!(normal_directory(path).unwrap(), normal);
    }
    let bad = [
        ("", "must not be empty"),
        ("   ", "must not be empty"),
        ("foo/", "must not end with a path separator"),
        ("foo\\", "must not end with a path separator"),
        ("foo/../bar.txt", "'..' segments"),
        ("./bar.txt", "'..' segments"),
        ("C:/abs/path", "must be relative"),
        ("\\rooted", "must be relative"),
        ("/foo/bar.txt", "must be relative"),
    ];
    for (path, words) in bad {
        refused(normal_file(path), words);
    }
}

#[tokio::test]
async fn test_matches_glob_is_case_insensitive_and_optional() {
    let store = memory();
    let write = |name| store.write(name, "x", WriteMode::Replace);
    for name in ["notes.MD", "research_one.txt", "plan.txt"] {
        write(name).await.unwrap();
    }
    let with = |glob: &str| found(&*store, FileQuery::new("", "x").with_glob(glob));
    assert_eq!(with("*.md").await, ["notes.MD"]);
    assert_eq!(with("research*").await, ["research_one.txt"]);
    let all = ["notes.MD", "plan.txt", "research_one.txt"];
    assert_eq!(found(&*store, FileQuery::new("", "x")).await, all);
    assert_eq!(with("").await, all);
    assert_eq!(with("   ").await, all);
}

#[test]
fn test_file_search_match_round_trips() {
    let raw = json!({"line_number": 3, "line": "error: boom"});
    let value: FileMatch = serde_json::from_value(raw.clone()).unwrap();
    let same = FileMatch {
        line_number: 3,
        line: "error: boom".to_owned(),
    };
    assert_eq!(value, same);
    assert_eq!(serde_json::to_value(&value).unwrap(), raw);
    assert!(format!("{value:?}").starts_with("FileMatch"));

    let bad = [
        (
            json!({"line_number": 0, "line": "oops"}),
            "positive integer",
        ),
        (json!({"line_number": "1", "line": "oops"}), "invalid type"),
        (json!({"line_number": 1, "line": 42}), "invalid type"),
    ];
    for (raw, words) in bad {
        let error = serde_json::from_value::<FileMatch>(raw).unwrap_err();
        assert!(error.to_string().contains(words), "{error}");
    }
}

#[test]
fn test_file_search_result_round_trips() {
    let raw = json!({
        "file_name": "notes.md",
        "snippet": "hello error world",
        "matching_lines": [{"line_number": 2, "line": "error one"}],
    });
    let result: FileSearchResult = serde_json::from_value(raw.clone()).unwrap();
    assert_eq!(result.file_name, "notes.md");
    assert_eq!(result.snippet, "hello error world");
    let line = FileMatch {
        line_number: 2,
        line: "error one".to_owned(),
    };
    assert_eq!(result.matching_lines, [line]);
    assert_eq!(serde_json::to_value(&result).unwrap(), raw);

    for lines in [json!({}), json!(["not-a-dict"])] {
        let raw = json!({"file_name": "x", "snippet": "", "matching_lines": lines});
        assert!(serde_json::from_value::<FileSearchResult>(raw).is_err());
    }
}

#[test]
fn test_slice_lines_returns_inclusive_range() {
    let lines = |text, start, end| line_range(text, start, end).unwrap();
    assert_eq!(lines("a\nb\nc\n", 1, Some(2)), ["a\n", "b\n"]);
    assert_eq!(lines("a\nb\nc\n", 2, Some(2)), ["b\n"]);
    // The empty line at the end is a line too.
    assert_eq!(lines("a\nb\n", 1, None), ["a\n", "b\n", ""]);
    assert_eq!(lines("a\nb\n", 3, Some(3)), [""]);
    assert_eq!(lines("", 1, None), [""]);
    assert_eq!(lines("a\nb\n", 1, Some(99)), lines("a\nb\n", 1, None));
    assert_eq!(lines("a\r\nb", 1, Some(1)), ["a\r\n"]);
}

#[test]
fn test_slice_lines_rejects_invalid_ranges() {
    let bad = [
        (0, None, "start_line must be a positive integer, got 0."),
        (1, Some(0), "end_line must be a positive integer, got 0."),
        (
            3,
            Some(2),
            "end_line (2) must not be less than start_line (3).",
        ),
        (99, None, "start_line 99 is out of range"),
    ];
    for (start, end, words) in bad {
        refused(line_range("a\nb\n", start, end), words);
    }
}

#[test]
fn test_split_lines_is_the_published_rule() {
    let texts: [(&str, &[&str]); 6] = [
        ("a\nb\n", &["a\n", "b\n", ""]),
        ("a\rb", &["a\rb"]),
        ("", &[""]),
        ("x", &["x"]),
        ("a\r\nb\r\n", &["a\r\n", "b\r\n", ""]),
        ("a\x0cb\nc", &["a\x0cb\n", "c"]),
    ];
    for (text, lines) in texts {
        assert_eq!(split_lines(text).collect::<Vec<_>>(), lines);
        assert_eq!(line_range(text, 1, None).unwrap(), lines);
    }
}

#[test]
fn test_scan_content_numbers_by_split_lines() {
    let text = "alpha\r\nbeta match\r\ngamma\r\n";
    let pattern = SearchPattern::new("match", Duration::from_secs(10)).unwrap();
    let result = pattern.scan("f.txt", text).unwrap().unwrap();
    let line = &result.matching_lines[0];
    let same = split_lines(text).nth(line.line_number - 1);
    assert_eq!(same, Some(&*line.line));
}
