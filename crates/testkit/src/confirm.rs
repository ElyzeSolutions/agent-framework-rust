//! The rule of each chat client: a call can run only after the provider confirmed the end of the answer.

use agent_framework_core::types::{ChatResponse, ChatResponseUpdate, ErrorKind, Result};
use agent_framework_core::{ChatStream, is_local_call};
use futures_util::StreamExt as _;

/// Reads an answer whose end does not confirm its calls, and checks that no reader can run one.
///
/// - The answer is an error of the kind `ResponseInvalidated`. The tool loop runs nothing then.
/// - Or it is complete, and each call in it is only there for information. A reader that joins the updates sees the same.
///
/// # Errors
///
/// The client refused the answer. Both results keep the rule, and the test decides which one it wants.
///
/// # Panics
///
/// The client does not keep the rule, or the updates do not join.
pub async fn check_no_local_call(mut answer: ChatStream) -> Result<ChatResponse> {
    let mut updates: Vec<ChatResponseUpdate> = Vec::new();
    while let Some(update) = answer.next().await {
        match update {
            Ok(update) => updates.push(update),
            Err(_) => break,
        }
    }
    let end = answer.finish().await;
    match &end {
        Err(error) => assert_eq!(error.kind(), ErrorKind::ResponseInvalidated, "{error}"),
        Ok(response) => {
            check(response, "the final answer");
            check(&joined(updates), "the updates");
        }
    }
    end
}

#[expect(clippy::expect_used, reason = "only tests call this")]
fn joined(updates: Vec<ChatResponseUpdate>) -> ChatResponse {
    ChatResponse::from_updates(updates).expect("the updates join")
}

fn check(response: &ChatResponse, place: &str) {
    let mut contents = response.messages.iter().flat_map(|it| &it.contents);
    let call = contents.find(|content| is_local_call(content));
    assert!(call.is_none(), "{place} has a call that can run: {call:?}");
}
