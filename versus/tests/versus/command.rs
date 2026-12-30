//! The program `versus` with another program as the runner.
#![cfg(unix)]

use std::process::{Command, Output};

fn versus(words: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_versus"))
        .env("VERSUS_ROOT", env!("CARGO_MANIFEST_DIR"))
        .args(words)
        .output()
        .unwrap()
}

#[test]
fn a_filter_without_a_match_is_not_a_success() {
    for words in [
        &["compare", "no_such_name", "--", "true"][..],
        &["record", "--check", "no_such_name"],
        &["record", "no_such_name"],
    ] {
        let output = versus(words);
        let text = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(2), "{words:?} {text}");
        assert!(text.contains("no scenario has \"no_such_name\""), "{text}");
    }
}

#[test]
fn compare_goes_on_after_a_failure_and_says_what_is_wrong() {
    let runner = r#"while read -r line; do echo '{"failed": "no such client"}'; done"#;
    let output = versus(&["compare", "history/reasoning_", "--", "sh", "-c", runner]);
    let text = String::from_utf8(output.stdout).unwrap();
    assert_eq!(output.status.code(), Some(1), "{text}");
    assert!(
        text.contains("history/reasoning_local: the runner sh: no such client"),
        "{text}"
    );
    assert!(text.contains("history/reasoning_service: "), "{text}");
    assert!(text.contains("0 of 5 scenarios are the same"), "{text}");
}
