//! Reads the JSON of a manager.

use std::time::{Duration, Instant};

use agent_framework_core::types::{AgentResponse, Message, Result};
use agent_framework_orchestrations::{AgentOrchestrationOutput, fence_bodies};
use serde_json::json;

fn read(text: &str) -> Result<AgentOrchestrationOutput> {
    AgentOrchestrationOutput::read(&AgentResponse::from(Message::assistant(text)))
}

fn assert_no_json(text: &str) {
    let error = read(text).unwrap_err();
    let expected = "Failed to parse agent orchestration output";
    assert!(error.message().contains(expected), "{error}");
}

#[test]
fn test_agent_orchestrator_parses_fenced_json() {
    let json = r#"{"terminate": true, "reason": "done", "final_message": "bye"}"#;
    let texts = [
        format!("```json\n{json}\n```"),
        format!("```\n{json}\n```"),
        format!("```JSON\r\n{json}\r\n```"),
        format!("```json {json} ```"),
        format!("Here is my decision:\n```json\n{json}\n```"),
        format!("```application/json\n{json}\n```"),
        format!("``` json\n{json}\n```"),
        format!("```{json}```"),
        format!("````json\n{json}\n````"),
        format!(
            "Draft:\n```json\n{{\"terminate\": false, \"reason\": \"draft\"}}\n```\nFinal:\n```json\n{json}\n```"
        ),
    ];
    for text in texts {
        let output = read(&text).unwrap();
        assert!(output.terminate, "{text}");
        assert_eq!(output.final_message.unwrap(), "bye");
    }
}

#[test]
fn test_agent_orchestrator_parses_fenced_json_with_nested_fence_in_final_message() {
    let message = "Run this:\n```python\nprint('hi')\n```\nDone.";
    let json = json!({"terminate": true, "reason": "done", "final_message": message});
    let output = read(&format!("```json\n{json:#}\n```")).unwrap();
    assert!(output.terminate);
    assert_eq!(output.final_message.unwrap(), message);
}

#[test]
fn test_agent_orchestrator_rejects_unterminated_fence_in_linear_time() {
    let (spaces, tabs) = (" ".repeat(200_000), "\t".repeat(200_000));
    let started = Instant::now();
    assert_no_json(&format!("```json\n{spaces}\n{tabs}"));
    // Many backticks that never end a line are as bad.
    assert_no_json(&format!("```json\n{}", "```x ".repeat(100_000)));
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[test]
fn test_extract_markdown_fence_bodies() {
    let cases: [(&str, &[&str]); 7] = [
        ("no fences here", &[]),
        ("```json\n{}\n```", &["{}"]),
        (
            "```\nfirst\n```\ntext\n```py\nsecond\n```",
            &["first", "second"],
        ),
        (
            "````md\nouter\n```py\ninner\n```\n````",
            &["outer\n```py\ninner\n```"],
        ),
        (
            "```json\n{\"a\": \"x ``` y\"}\n```",
            &["{\"a\": \"x ``` y\"}"],
        ),
        ("```json\n{}", &[]),
        ("```\n```", &[]),
    ];
    for (text, expected) in cases {
        assert_eq!(fence_bodies(text), expected, "{text}");
    }
}

#[test]
fn test_agent_orchestrator_rejects_fenced_non_json() {
    assert_no_json("```json\nnot json\n```");
}
