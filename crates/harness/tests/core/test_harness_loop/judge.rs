//! Another model says whether the request has its answer.

use agent_framework_core::types::{ChatResponse, Error, ErrorKind};
use agent_framework_core::{ChatOptions, ResponseFormat};
use agent_framework_harness::looping::{AgentLoop, Judge, JudgeVerdict};
use agent_framework_testkit::{FakeClient, say};
use serde_json::json;

use super::{Seen, alone, asked, goes, has, looping};
use crate::talk::Talk;

/// A judge that says this, and an agent with it.
fn judged(verdicts: &[&str]) -> (FakeClient, Talk) {
    judged_with(verdicts, |judge| judge)
}

fn judged_with(verdicts: &[&str], change: impl FnOnce(Judge) -> Judge) -> (FakeClient, Talk) {
    let client = FakeClient::new(verdicts.iter().copied().map(say));
    let judge = change(Judge::new(client.clone()));
    (client, looping(AgentLoop::judged_by(judge), &[]))
}

/// How often the agent and the judge were asked.
async fn calls(verdicts: &[&str]) -> (usize, usize) {
    let (judge, talk) = judged(verdicts);
    goes(&talk, "solve it").await;
    (talk.client.calls(), judge.calls())
}

#[tokio::test]
async fn test_judge_stops_when_answered_on_first_pass() {
    assert_eq!(calls(&["VERDICT: DONE"]).await, (1, 1));
}

#[tokio::test]
async fn test_judge_continues_until_answered() {
    assert_eq!(calls(&["VERDICT: MORE", "VERDICT: DONE"]).await, (2, 2));
}

#[tokio::test]
async fn test_judge_text_fallback_negative_verdict_keeps_looping() {
    let verdicts = [
        "{\"answered\": false}\nVERDICT: MORE",
        "{\"answered\": true}\nVERDICT: DONE",
    ];
    assert_eq!(calls(&verdicts).await, (2, 2));
}

/// The last round is not judged.
#[tokio::test]
async fn test_judge_text_fallback_without_marker_keeps_looping() {
    let verdicts = ["The response looks reasonable."; 20];
    assert_eq!(calls(&verdicts).await, (5, 4));
}

#[tokio::test]
async fn test_judge_respects_default_max_iterations() {
    assert_eq!(calls(&["VERDICT: MORE"; 20]).await, (5, 4));
}

#[tokio::test]
async fn test_judge_requests_structured_output() {
    let (judge, talk) = judged(&[r#"{"answered": true}"#]);
    goes(&talk, "solve it").await;
    let requests = judge.requests();
    let format = requests[0].options.response_format.as_ref().unwrap();
    let text = format!("{format:?}");
    assert!(text.contains("JudgeVerdict"), "{text}");
    assert!(text.contains("answered"), "{text}");
}

#[tokio::test]
async fn test_judge_supports_provider_response_format_and_async_verdict_parser() {
    let format = ResponseFormat::schema("Own", json!({"type": "provider_boolean"}));
    let own = format.clone();
    let seen = Seen::default();
    let sees = seen.clone();
    let read = move |answer: ChatResponse| {
        let sees = sees.clone();
        async move {
            tokio::task::yield_now().await;
            sees.add(answer.text());
            Ok(JudgeVerdict {
                answered: answer.text() == "complete",
                reasoning: "Add the missing detail.".to_owned(),
            })
        }
    };
    let (judge, talk) = judged_with(&["incomplete", "complete"], |judge| {
        judge
            .options(|options: &mut ChatOptions| options.response_format = Some(own))
            .verdict_async(read)
    });
    goes(&talk, "solve it").await;
    assert_eq!(talk.client.calls(), 2);
    let formats: Vec<_> = judge.requests();
    let formats = formats
        .iter()
        .map(|request| request.options.response_format.clone());
    let expected = [Some(format.clone()), Some(format)];
    assert_eq!(formats.collect::<Vec<_>>(), expected);
    assert_eq!(seen.all(), ["incomplete", "complete"]);
    assert!(has(&asked(&talk.client, 1), "Add the missing detail."));
}

/// The compiler refuses a value of another type. What a parser can still do is to fail, and then nobody guesses from the text.
#[tokio::test]
async fn test_judge_rejects_invalid_custom_verdict_parser_result_without_text_fallback() {
    let refuse = |_: &ChatResponse| {
        let text = "this is no verdict";
        Err(Error::new(ErrorKind::InvalidValue, text))
    };
    let (judge, talk) = judged_with(&["VERDICT: DONE"], |judge| judge.verdict(refuse));
    let error = alone(&talk, "solve it").await.end.unwrap_err();
    assert!(error.to_string().contains("this is no verdict"), "{error}");
    assert_eq!((talk.client.calls(), judge.calls()), (1, 1));
}

#[tokio::test]
async fn test_judge_uses_structured_value_to_stop() {
    let verdict = r#"{"answered": true, "reasoning": "done"}"#;
    assert_eq!(calls(&[verdict]).await, (1, 1));
}

#[tokio::test]
async fn test_judge_uses_structured_value_to_continue() {
    let verdicts = [r#"{"answered": false}"#, r#"{"answered": true}"#];
    assert_eq!(calls(&verdicts).await, (2, 2));
}

#[tokio::test]
async fn test_judge_feedback_is_returned_to_agent() {
    let (_, talk) = judged(&[
        r#"{"answered": false, "reasoning": "Mention the moon too."}"#,
        r#"{"answered": true, "reasoning": "Looks complete."}"#,
    ]);
    goes(&talk, "explain the night sky").await;
    assert_eq!(talk.client.calls(), 2);
    assert!(has(&asked(&talk.client, 1), "Mention the moon too."));
}

#[tokio::test]
async fn test_judge_criteria_injects_agent_instruction_and_judge_criteria() {
    let criteria = ["Mentions the moon", "Cites a source"];
    let done = r#"{"answered": true}"#;
    let (judge, talk) = judged_with(&[done], |judge| judge.criteria(criteria));
    goes(&talk, "explain the night sky").await;
    let instructions = asked(&judge, 0).remove(0);
    for one in criteria {
        assert!(has(&asked(&talk.client, 0), one));
        assert!(instructions.contains(one), "{instructions}");
    }
}

#[tokio::test]
async fn test_judge_custom_instructions_template_substitutes_criteria() {
    let (judge, talk) = judged_with(&[r#"{"answered": true}"#], |judge| {
        judge
            .instructions("Judge strictly. Criteria:{{criteria}}")
            .criteria(["Is concise"])
    });
    goes(&talk, "write a haiku").await;
    let instructions = asked(&judge, 0).remove(0);
    assert!(instructions.starts_with("Judge strictly."));
    assert!(instructions.contains("Is concise"));
    assert!(!instructions.contains("{{criteria}}"));
}

#[tokio::test]
async fn test_judge_without_criteria_strips_placeholder() {
    let (judge, talk) = judged(&[r#"{"answered": true}"#]);
    goes(&talk, "solve it").await;
    assert!(!asked(&judge, 0)[0].contains("{{criteria}}"));
    assert_eq!(asked(&talk.client, 0), ["solve it"]);
}
