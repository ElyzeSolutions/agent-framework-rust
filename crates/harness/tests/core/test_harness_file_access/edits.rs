//! The tools that change a part of a file.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::Turn;
use agent_framework_harness::files::FileStore;
use serde_json::{Value, json};
use tokio::sync::Semaphore;
use tokio::time::timeout;

use super::{memory, tools};
use crate::stores::{Call, Changed, shared, text, write};
use crate::support::call;

async fn edit(turn: &Turn, name: &str, edits: Value) -> String {
    let arguments = json!({"file_name": name, "edits": edits});
    call(turn, "file_access_replace_lines", arguments).await
}

#[tokio::test]
async fn test_file_access_replace() {
    let store = memory();
    let turn = tools(shared(&store)).await;
    let replace = async |name: &str, old: &str, new: &str, all: bool| {
        let arguments = json!({
            "file_name": name, "old_string": old, "new_string": new, "replace_all": all,
        });
        call(&turn, "file_access_replace", arguments).await
    };
    write(&*store, "a.txt", "foo bar foo").await;
    assert!(
        replace("a.txt", "zzz", "q", false)
            .await
            .contains("not found")
    );
    assert!(
        replace("a.txt", "foo", "baz", false)
            .await
            .contains("2 times")
    );
    let answer = replace("a.txt", "foo", "baz", true).await;
    assert!(answer.contains("2 occurrence"));
    assert_eq!(text(&*store, "a.txt").await, "baz bar baz");

    write(&*store, "u.txt", "alpha beta gamma").await;
    let one = json!({"file_name": "u.txt", "old_string": "beta", "new_string": "BETA"});
    let answer = call(&turn, "file_access_replace", one).await;
    assert!(answer.contains("1 occurrence"));
    assert_eq!(text(&*store, "u.txt").await, "alpha BETA gamma");
    assert!(
        replace("none.txt", "x", "y", false)
            .await
            .contains("not found")
    );
}

#[tokio::test]
async fn test_file_access_replace_lines() {
    let store = memory();
    let turn = tools(shared(&store)).await;
    let good = [
        // The caller gives the line end.
        (
            "one\ntwo\nthree",
            json!([{"line_number": 2, "new_line": "TWO\n"}]),
            "one\nTWO\nthree",
        ),
        // An empty text removes the line with its end.
        (
            "line1\nline2\nline3\n",
            json!([{"line_number": 2, "new_line": ""}]),
            "line1\nline3\n",
        ),
        (
            "line1\nline2",
            json!([{"line_number": 2, "new_line": ""}]),
            "line1\n",
        ),
        (
            "a\nb\nc\n",
            json!([{"line_number": 1, "new_line": ""}, {"line_number": 3, "new_line": "C\n"}]),
            "b\nC\n",
        ),
        // One line can become several.
        (
            "a\nb\nc\n",
            json!([{"line_number": 2, "new_line": "b1\nb2\n"}]),
            "a\nb1\nb2\nc\n",
        ),
        (
            "line1\r\nline2\r\nline3",
            json!([{"line_number": 2, "new_line": "CHANGED\r\n"}]),
            "line1\r\nCHANGED\r\nline3",
        ),
    ];
    for (before, edits, after) in good {
        write(&*store, "a.txt", before).await;
        let count = edits.as_array().unwrap().len();
        let answer = edit(&turn, "a.txt", edits).await;
        assert_eq!(answer, format!("Replaced {count} line(s) in 'a.txt'."));
        assert_eq!(text(&*store, "a.txt").await, after);
    }

    let bad = [
        (json!([{"line_number": 9, "new_line": "x"}]), "out of range"),
        (json!([]), "At least one line edit"),
        (
            json!([{"line_number": 1, "new_line": "x"}, {"line_number": 1, "new_line": "y"}]),
            "Duplicate",
        ),
    ];
    write(&*store, "a.txt", "one\ntwo\nthree").await;
    for (edits, words) in bad {
        assert!(edit(&turn, "a.txt", edits).await.contains(words));
        assert_eq!(text(&*store, "a.txt").await, "one\ntwo\nthree");
    }
}

#[tokio::test]
async fn test_file_access_providers_sharing_a_store_keep_concurrent_edits() {
    let texts = [
        json!({"old_string": "A=0", "new_string": "A=1"}),
        json!({"old_string": "B=0", "new_string": "B=1"}),
    ];
    let lines = [
        json!({"edits": [{"line_number": 1, "new_line": "A=1\n"}]}),
        json!({"edits": [{"line_number": 2, "new_line": "B=1\n"}]}),
    ];
    // The second name is the same file in this store.
    for second_name in ["notes.txt", "NOTES.txt"] {
        for (tool, edits) in [
            ("file_access_replace", &texts),
            ("file_access_replace_lines", &lines),
        ] {
            let inner = memory();
            write(&*inner, "notes.txt", "A=0\nB=0\n").await;
            let store = Changed::slow(shared(&inner));
            let turns = (tools(Arc::clone(&store)).await, tools(store).await);
            let [mut one, mut two] = edits.clone();
            one["file_name"] = json!("notes.txt");
            two["file_name"] = json!(second_name);
            let answers = tokio::join!(call(&turns.0, tool, one), call(&turns.1, tool, two));
            assert!(answers.0.starts_with("Replaced 1 "), "{}", answers.0);
            assert!(answers.1.starts_with("Replaced 1 "), "{}", answers.1);
            assert_eq!(text(&*inner, "notes.txt").await, "A=1\nB=1\n");
        }
    }
}

/// Python compares the locks. Here one edit stops in the middle, and we see which other ones must wait for it.
#[tokio::test]
async fn test_store_write_lock_folds_unicode_and_case_variants_of_a_folder() {
    let gate = Arc::new(Semaphore::new(0));
    let inner = memory();
    for folder in ["caf\u{e9}", "cafe\u{301}", "cafe"] {
        write(&*inner, &format!("{folder}/other.txt"), "0").await;
    }
    write(&*inner, "caf\u{e9}/stop.txt", "0").await;
    let wait = Arc::clone(&gate);
    let store: Arc<dyn FileStore> = Changed::asking(inner, move |call, path| {
        let gate = Arc::clone(&wait);
        async move {
            if call == Call::Read && path.ends_with("stop.txt") {
                gate.acquire().await.unwrap().forget();
            }
            Ok(())
        }
    });
    let (first, second) = (tools(Arc::clone(&store)).await, tools(store).await);
    let change = |folder: &str, name: &str| {
        let file = format!("{folder}/{name}");
        json!({"file_name": file, "old_string": "0", "new_string": "1"})
    };
    let tool = "file_access_replace";
    let stopped = call(&first, tool, change("caf\u{e9}", "stop.txt"));
    let others = async {
        // The first edit has its lock by now.
        tokio::time::sleep(Duration::from_millis(20)).await;
        let free = call(&second, tool, change("cafe", "other.txt"));
        let free = timeout(Duration::from_secs(10), free).await.unwrap();
        assert!(free.starts_with("Replaced 1 "), "{free}");
        for folder in ["caf\u{e9}", "cafe\u{301}", "CAF\u{c9}"] {
            let edit = call(&second, tool, change(folder, "other.txt"));
            let edit = timeout(Duration::from_millis(50), edit).await;
            assert!(edit.is_err(), "{folder} did not wait.");
        }
        gate.add_permits(1);
    };
    let (answer, ()) = tokio::join!(stopped, others);
    assert!(answer.starts_with("Replaced 1 "), "{answer}");
}

#[tokio::test]
async fn test_replace_lines_applies_when_expected_line_matches() {
    let store = memory();
    write(&*store, "f.txt", "one\ntwo\nthree\n").await;
    let turn = tools(shared(&store)).await;
    let edits = json!([{"line_number": 2, "new_line": "TWO\n", "expected_line": "two"}]);
    edit(&turn, "f.txt", edits).await;
    assert_eq!(text(&*store, "f.txt").await, "one\nTWO\nthree\n");
}

#[tokio::test]
async fn test_replace_lines_refuses_when_expected_line_differs() {
    let store = memory();
    write(&*store, "f.txt", "one\ntwo\nthree\n").await;
    let turn = tools(shared(&store)).await;
    let edits = json!([{"line_number": 3, "new_line": "X\n", "expected_line": "two"}]);
    let answer = edit(&turn, "f.txt", edits).await;
    assert!(answer.contains("does not match the expected text"));
    assert_eq!(text(&*store, "f.txt").await, "one\ntwo\nthree\n");
}

#[tokio::test]
async fn test_expected_line_ignores_the_line_terminator() {
    let store = memory();
    write(&*store, "f.txt", "alpha\r\nbeta\r\n").await;
    let turn = tools(shared(&store)).await;
    let edits = json!([{"line_number": 2, "new_line": "BETA\r\n", "expected_line": "beta\r\n"}]);
    edit(&turn, "f.txt", edits).await;
    assert_eq!(text(&*store, "f.txt").await, "alpha\r\nBETA\r\n");
}

#[tokio::test]
async fn test_replace_lines_without_expected_line_is_unchanged() {
    let store = memory();
    write(&*store, "f.txt", "one\ntwo\n").await;
    let turn = tools(shared(&store)).await;
    edit(
        &turn,
        "f.txt",
        json!([{"line_number": 1, "new_line": "ONE\n"}]),
    )
    .await;
    assert_eq!(text(&*store, "f.txt").await, "ONE\ntwo\n");
}

#[tokio::test]
async fn test_expected_line_does_not_ignore_a_lone_carriage_return() {
    let store = memory();
    write(&*store, "f.txt", "first\nvalue\r").await;
    let turn = tools(shared(&store)).await;
    // Without a `\n` after it the `\r` is a letter.
    let edits = json!([{"line_number": 2, "new_line": "REPLACED\n", "expected_line": "value"}]);
    let answer = edit(&turn, "f.txt", edits).await;
    assert!(answer.contains("does not match the expected text"));
    assert_eq!(text(&*store, "f.txt").await, "first\nvalue\r");
}
