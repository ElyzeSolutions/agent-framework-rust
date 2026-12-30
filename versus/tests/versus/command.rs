//! The program `versus` with another program as the runner.
#![cfg(unix)]

use std::process::Command;

#[test]
fn compare_goes_on_after_a_failure_and_says_what_is_wrong() {
    let runner = r#"while read -r line; do echo '{"failed": "no such client"}'; done"#;
    let output = Command::new(env!("CARGO_BIN_EXE_versus"))
        .env("VERSUS_ROOT", env!("CARGO_MANIFEST_DIR"))
        .args(["compare", "history/reasoning_", "--", "sh", "-c", runner])
        .output()
        .unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    assert_eq!(output.status.code(), Some(1), "{text}");
    assert!(
        text.contains("history/reasoning_local: the runner sh: no such client"),
        "{text}"
    );
    assert!(text.contains("history/reasoning_service: "), "{text}");
    assert!(text.contains("0 of 5 scenarios are the same"), "{text}");
}
