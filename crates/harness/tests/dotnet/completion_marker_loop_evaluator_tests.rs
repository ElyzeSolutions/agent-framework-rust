//! `CompletionMarkerLoopEvaluatorTests.cs`

use agent_framework_harness::looping::{AgentLoop, CompletionMarker};

use super::{decide, next_text};

/// The text of the next round, after an answer without the word.
async fn after(marker: &CompletionMarker, answer: &str) -> String {
    next_text(&decide(marker, "go".into(), answer).await).unwrap()
}

#[test]
fn completion_marker_loop_evaluator_invalid_marker_throws() {
    for marker in ["", "   "] {
        let agent_loop = AgentLoop::new(CompletionMarker::new(marker));
        agent_loop.check().unwrap_err();
    }
    let good = AgentLoop::new(CompletionMarker::new("DONE"));
    good.check().unwrap();
}

#[tokio::test]
async fn evaluate_async_marker_absent_continues_with_default_feedback_async() {
    let marker = CompletionMarker::new("DONE");
    let decision = decide(&marker, "go".into(), "still working").await;
    assert!(decision.goes_on());
    let text = next_text(&decision).unwrap();
    assert_eq!(decision.feedback(), Some(text.as_str()));
    assert!(text.contains("DONE"), "{text}");
    assert!(!text.contains("{completion_marker}"), "{text}");
}

#[tokio::test]
async fn evaluate_async_marker_absent_custom_template_is_honored_async() {
    let marker = CompletionMarker::new("FINISHED")
        .with_text("Keep going and finish with {completion_marker} when done.");
    let expected = "Keep going and finish with FINISHED when done.";
    assert_eq!(after(&marker, "still working").await, expected);
}

/// The text of the answer is not a part of the template, so its braces stay.
#[tokio::test]
async fn evaluate_async_marker_absent_custom_template_substitutes_last_response_async() {
    let marker = CompletionMarker::new("FINISHED").with_text(
        "Your previous attempt was: '{last_response}'. Finish with {completion_marker}.",
    );
    for name in ["candidate name: NoteNest", "{completion_marker}"] {
        let expected = format!("Your previous attempt was: '{name}'. Finish with FINISHED.");
        assert_eq!(after(&marker, name).await, expected);
    }
}

#[tokio::test]
async fn evaluate_async_marker_absent_default_template_does_not_include_last_response_async() {
    let marker = CompletionMarker::new("DONE");
    let text = after(&marker, "candidate name: NoteNest").await;
    assert!(!text.contains("NoteNest"), "{text}");
}
