//! Which ends of an answer let its calls run.

use agent_framework_core::types::{
    ChatResponse, Content, ErrorKind, FinishReason, FunctionCall, Message, Result, Role,
};
use agent_framework_core::{confirm_answer, is_local_call};

fn call() -> Content {
    Content::function_call("c1", "send", "{}")
}

fn confirm(
    contents: &[Content],
    reason: Option<&FinishReason>,
    is_complete: bool,
) -> Result<ChatResponse> {
    let message = Message::new(Role::ASSISTANT, contents.to_vec());
    let mut response = ChatResponse::new(vec![message]);
    response.finish_reason = reason.cloned();
    confirm_answer(response, is_complete)
}

#[test]
fn only_an_end_that_fits_a_call_confirms_it() {
    for is_complete in [false, true] {
        for reason in [FinishReason::TOOL_CALLS, FinishReason::STOP] {
            confirm(&[call()], Some(&reason), is_complete).unwrap();
        }
        for reason in ["length", "content_filter", "refusal", "error", "new"] {
            let reason = FinishReason::from(reason);
            let error = confirm(&[call()], Some(&reason), is_complete).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::ResponseInvalidated);
            assert_eq!(error.detail::<FinishReason>(), Some(&reason));
            assert!(error.message().contains(reason.as_str()));
        }
    }
}

#[test]
fn without_a_reason_only_a_complete_answer_is_good() {
    let error = confirm(&[call()], None, false).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ResponseInvalidated);
    confirm(&[call()], None, true).unwrap();
}

#[test]
fn other_contents_need_no_confirmation() {
    let shown = Content::from(FunctionCall {
        informational_only: true,
        ..FunctionCall::new("c1", "send", "{}")
    });
    let hosted = Content::from(FunctionCall {
        hosted: true,
        ..FunctionCall::new("c2", "search", "{}")
    });
    let contents = [Content::text("a"), shown, hosted];
    assert!(!contents.iter().any(is_local_call));
    for is_complete in [false, true] {
        confirm(&contents, Some(&FinishReason::LENGTH), is_complete).unwrap();
        confirm(&contents, None, is_complete).unwrap();
    }
}

/// The reason is a text of the service, so it can be long.
#[test]
fn an_error_shows_only_the_start_of_a_long_reason() {
    let reason = FinishReason::from("x".repeat(100_000));
    let error = confirm(&[call()], Some(&reason), true).unwrap_err();
    assert!(error.message().len() < 300);
}
