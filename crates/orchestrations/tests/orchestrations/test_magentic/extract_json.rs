//! The JSON in the answer of a model.

use agent_framework_orchestrations::MagenticProgressLedger;

const REST: &str = r#""is_in_loop": {"answer": false}, "is_progress_being_made": {"answer": true}"#;

fn check(texts: &[&str]) {
    for text in texts {
        let text = text.replace("REST", REST);
        let ledger = MagenticProgressLedger::read(&text);
        let ledger = ledger.unwrap_or_else(|error| panic!("{text}: {error}"));
        assert!(ledger.is_request_satisfied.answer, "{text}");
    }
}

#[test]
fn test_extract_json_reads_first_fenced_object() {
    check(&[
        "Ledger:\n```json\n{\"is_request_satisfied\": {\"answer\": true}, REST}\n```",
        "```application/json\n{\"is_request_satisfied\": {\"answer\": true}, REST}\n```",
        "```py\nprint(1)\n```\n```json\n{\"is_request_satisfied\": {\"answer\": true}, REST}\n```",
        "```json\n{\"is_request_satisfied\": {\"answer\": true}, REST, \"note\": \"use ```py``` here\"}\n```",
        "No fence: {\"is_request_satisfied\": {\"answer\": true}, REST} trailing",
    ]);
}

#[test]
fn test_extract_json_ignores_braces_inside_strings() {
    check(&[
        r#"{"is_request_satisfied": {"answer": true, "reason": "The f-string is missing its closing } so add it."}, REST}"#,
        r#"Ledger: {"is_request_satisfied": {"answer": true, "reason": "Open the block with { and keep going"}, REST} done"#,
        r#"{"is_request_satisfied": {"answer": true, "reason": "Escaped quote \" then a brace }"}, REST}"#,
    ]);
}
