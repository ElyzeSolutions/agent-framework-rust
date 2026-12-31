//! Work that goes on at the provider, in a stream that is held back.

use agent_framework_core::ResponseStream;
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, ChatResponse, ChatResponseUpdate, ContinuationToken,
    OperationState,
};
use futures_util::stream;
use serde_json::json;

use super::read;

#[expect(clippy::unnecessary_wraps, reason = "the field is an option")]
fn token(response_id: &str) -> Option<ContinuationToken> {
    let token = json!({"response_id": response_id});
    Some(serde_json::from_value(token).unwrap())
}

macro_rules! replacement_preserves_terminal_operation_state {
    ($response:ident, $update:ident) => {{
        let with_token = $update {
            continuation_token: token("resp_1"),
            operation_state: Some(OperationState::InProgress),
            ..$update::default()
        };
        let terminal = $update {
            operation_state: Some(OperationState::Terminal),
            ..$update::default()
        };
        let source = stream::iter([Ok(with_token), Ok(terminal)]);
        let mut stream = ResponseStream::from_updates(source, $response::from_updates)
            .hold_and_change(
                |response| async move { Ok(Some(response)) },
                $response::to_updates,
            );
        let released = read(&mut stream).await.unwrap();
        assert!(!released.is_empty());
        let stale = $update {
            continuation_token: token("stale"),
            ..$update::default()
        };
        let all = [stale].into_iter().chain(released);
        let response = $response::from_updates(all).unwrap();
        assert_eq!(response.continuation_token, None);
    }};
}

#[tokio::test]
async fn test_buffered_chat_response_replacement_preserves_terminal_operation_state() {
    replacement_preserves_terminal_operation_state!(ChatResponse, ChatResponseUpdate);
}

#[tokio::test]
async fn test_buffered_agent_response_replacement_preserves_terminal_operation_state() {
    replacement_preserves_terminal_operation_state!(AgentResponse, AgentResponseUpdate);
}
