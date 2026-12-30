//! Work that goes on at the provider.

use agent_framework_types::{
    AgentResponse, AgentResponseUpdate, ChatResponse, ChatResponseUpdate, Content,
    ContinuationToken, OperationState,
};
use serde_json::json;

#[expect(clippy::unnecessary_wraps, reason = "the fields are options")]
fn token(id: &str) -> Option<ContinuationToken> {
    Some(ContinuationToken(super::map(&json!({"response_id": id}))))
}

/// Updates of a model: with a token, with a text, and without anything.
mod chat {
    use super::*;

    pub(super) fn with_token(id: &str, state: Option<OperationState>) -> ChatResponseUpdate {
        ChatResponseUpdate {
            continuation_token: token(id),
            operation_state: state,
            ..ChatResponseUpdate::default()
        }
    }

    pub(super) fn text(text: &str, state: OperationState) -> ChatResponseUpdate {
        ChatResponseUpdate {
            operation_state: Some(state),
            ..ChatResponseUpdate::new(vec![Content::text(text)])
        }
    }

    pub(super) fn terminal() -> ChatResponseUpdate {
        ChatResponseUpdate {
            operation_state: Some(OperationState::Terminal),
            ..ChatResponseUpdate::default()
        }
    }

    pub(super) fn through_json(updates: &[ChatResponseUpdate]) -> Vec<ChatResponseUpdate> {
        serde_json::from_str(&serde_json::to_string(updates).unwrap()).unwrap()
    }
}

/// The same updates of an agent.
mod agent {
    use super::*;

    pub(super) fn with_token(id: &str, state: Option<OperationState>) -> AgentResponseUpdate {
        chat::with_token(id, state).into()
    }

    pub(super) fn text(text: &str, state: OperationState) -> AgentResponseUpdate {
        chat::text(text, state).into()
    }

    pub(super) fn terminal() -> AgentResponseUpdate {
        chat::terminal().into()
    }

    pub(super) fn through_json(updates: &[AgentResponseUpdate]) -> Vec<AgentResponseUpdate> {
        serde_json::from_str(&serde_json::to_string(updates).unwrap()).unwrap()
    }
}

const WORKING: OperationState = OperationState::InProgress;

#[test]
fn test_chat_response_preserves_continuation_token_for_explicitly_in_progress_updates() {
    let first = ChatResponseUpdate {
        continuation_token: token("resp_1"),
        response_id: Some("resp_1".to_owned()),
        model: Some("gpt-5".to_owned()),
        ..chat::text("working", WORKING)
    };
    let response =
        ChatResponse::from_updates([first, chat::text("...still working", WORKING)]).unwrap();
    assert_eq!(response.continuation_token, token("resp_1"));
}

#[test]
fn test_chat_response_update_serialization_preserves_in_progress_continuation_token() {
    let updates = [
        chat::with_token("resp_1", Some(WORKING)),
        chat::text("...", WORKING),
    ];
    let response = ChatResponse::from_updates(chat::through_json(&updates)).unwrap();
    assert_eq!(response.continuation_token, token("resp_1"));
}

#[test]
fn test_chat_response_update_serialization_preserves_terminal_state() {
    let updates = [chat::with_token("resp_1", Some(WORKING)), chat::terminal()];
    let restored = chat::through_json(&updates);
    assert_eq!(restored[0].operation_state, Some(WORKING));
    assert_eq!(restored[1].operation_state, Some(OperationState::Terminal));
    assert_eq!(
        ChatResponse::from_updates(restored)
            .unwrap()
            .continuation_token,
        None
    );
}

#[test]
fn test_chat_response_terminal_update_clears_continuation_token() {
    let updates = [chat::with_token("resp_1", Some(WORKING)), chat::terminal()];
    assert_eq!(
        ChatResponse::from_updates(updates)
            .unwrap()
            .continuation_token,
        None
    );
}

#[test]
fn test_chat_response_legacy_tokenless_update_clears_continuation_token() {
    let stop = ChatResponseUpdate {
        finish_reason: Some("stop".into()),
        ..ChatResponseUpdate::default()
    };
    let response = ChatResponse::from_updates([chat::with_token("resp_1", None), stop]).unwrap();
    assert_eq!(response.continuation_token, None);
    assert_eq!(response.finish_reason, Some("stop".into()));
}

#[test]
fn test_agent_response_legacy_tokenless_update_clears_continuation_token() {
    let stop = AgentResponseUpdate {
        finish_reason: Some("stop".into()),
        ..AgentResponseUpdate::default()
    };
    let response = AgentResponse::from_updates([agent::with_token("resp_1", None), stop]).unwrap();
    assert_eq!(response.continuation_token, None);
    assert_eq!(response.finish_reason, Some("stop".into()));
}

#[test]
fn test_agent_response_update_preserves_continuation_token() {
    let updates = [
        agent::with_token("resp_1", Some(WORKING)),
        agent::text("...", WORKING),
    ];
    let response = AgentResponse::from_updates(updates).unwrap();
    assert_eq!(response.continuation_token, token("resp_1"));
}

#[test]
fn test_agent_response_update_serialization_preserves_in_progress_continuation_token() {
    let updates = [
        agent::with_token("resp_1", Some(WORKING)),
        agent::text("...", WORKING),
    ];
    let response = AgentResponse::from_updates(agent::through_json(&updates)).unwrap();
    assert_eq!(response.continuation_token, token("resp_1"));
}

#[test]
fn test_agent_response_update_serialization_preserves_terminal_state() {
    let updates = [
        agent::with_token("resp_1", Some(WORKING)),
        agent::terminal(),
    ];
    let restored = agent::through_json(&updates);
    assert_eq!(restored[0].operation_state, Some(WORKING));
    assert_eq!(restored[1].operation_state, Some(OperationState::Terminal));
    assert_eq!(
        AgentResponse::from_updates(restored)
            .unwrap()
            .continuation_token,
        None
    );
}

#[test]
fn test_agent_response_terminal_update_clears_continuation_token() {
    let updates = [
        agent::with_token("resp_1", Some(WORKING)),
        agent::terminal(),
    ];
    assert_eq!(
        AgentResponse::from_updates(updates)
            .unwrap()
            .continuation_token,
        None
    );
}

#[test]
fn test_map_chat_to_agent_update_preserves_terminal_signal() {
    let update = AgentResponseUpdate::from_chat(chat::terminal(), None);
    let updates = [agent::with_token("resp_1", None), update];
    assert_eq!(
        AgentResponse::from_updates(updates)
            .unwrap()
            .continuation_token,
        None
    );
}

#[test]
fn test_response_serialization_omits_private_operation_state() {
    let state = Some(OperationState::Terminal);
    let chat = ChatResponse {
        operation_state: state,
        ..ChatResponse::default()
    };
    let agent = AgentResponse {
        operation_state: state,
        ..AgentResponse::default()
    };
    let written = [
        serde_json::to_value(chat).unwrap(),
        serde_json::to_value(agent).unwrap(),
    ];
    for value in written {
        assert_eq!(value.get("_operation_state"), None);
        assert_eq!(value.get("operation_state"), None);
    }
}

#[test]
fn test_update_serialization_includes_explicit_operation_state() {
    let chat = serde_json::to_value(chat::terminal()).unwrap();
    let agent = serde_json::to_value(agent::terminal()).unwrap();
    assert_eq!(chat["_operation_state"], "terminal");
    assert_eq!(agent["_operation_state"], "terminal");
}

#[test]
fn test_chat_response_round_trip_preserves_terminal_operation_state() {
    let updates = [chat::with_token("resp_1", Some(WORKING)), chat::terminal()];
    let response = ChatResponse::from_updates(updates).unwrap();
    let mut again = vec![chat::with_token("stale", None)];
    again.extend(response.to_updates());
    assert_eq!(
        ChatResponse::from_updates(again)
            .unwrap()
            .continuation_token,
        None
    );
    assert_eq!(
        response.to_updates()[0].operation_state,
        Some(OperationState::Terminal)
    );
}

#[test]
fn test_agent_response_round_trip_preserves_terminal_operation_state() {
    let updates = [
        agent::with_token("resp_1", Some(WORKING)),
        agent::terminal(),
    ];
    let response = AgentResponse::from_updates(updates).unwrap();
    let mut again = vec![agent::with_token("stale", None)];
    again.extend(response.to_updates());
    assert_eq!(
        AgentResponse::from_updates(again)
            .unwrap()
            .continuation_token,
        None
    );
    assert_eq!(
        response.to_updates()[0].operation_state,
        Some(OperationState::Terminal)
    );
}
