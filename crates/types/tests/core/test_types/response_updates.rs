//! Fields of a whole answer: from updates, and back to updates.

use agent_framework_types::{
    AgentResponse, AgentResponseJoiner, AgentResponseUpdate, ChatResponse, ChatResponseUpdate,
    Content, ContinuationToken, FinishReason, MergeMode, Message, OperationState, Raw, Role,
    UsageDetails,
};
use serde_json::{Value, json};

use super::{for_both, map, some};

#[test]
fn test_response_only_update_does_not_create_message() {
    for_both!(Response, Update, Joiner => {
        let mut update = Update {
            response_id: some("response-1"),
            model: some("model-1"),
            created_at: some("2026-10-21T00:00:00Z"),
            finish_reason: Some(FinishReason::STOP),
            additional_properties: Some(map(&json!({"provider": {"key": "value"}}))),
            continuation_token: Some(ContinuationToken(map(&json!({"token": "next"})))),
            operation_state: Some(OperationState::InProgress),
            raw: Raw::new("raw"),
            ..Update::default()
        };
        set_owner(&mut update);
        let mut joiner = Joiner::new();
        joiner.push(update).unwrap();

        let response = joiner.response();
        assert_eq!(response.messages, []);
        assert_eq!(response.response_id, some("response-1"));
        assert_eq!(response.model, some("model-1"));
        assert_eq!(response.created_at, some("2026-10-21T00:00:00Z"));
        assert_eq!(response.finish_reason, Some(FinishReason::STOP));
        assert_eq!(response.additional_properties, map(&json!({"provider": {"key": "value"}})));
        assert_eq!(response.continuation_token.as_ref().unwrap().0["token"], "next");
        assert_eq!(response.raw.all::<&str>().collect::<Vec<_>>(), [&"raw"]);
        assert_eq!(response.operation_state, Some(OperationState::InProgress));
        assert_eq!(owner(response).as_deref(), Some("owner-1"));

        let state = Some(OperationState::Terminal);
        joiner.push(Update { operation_state: state, ..Update::default() }).unwrap();
        let response = joiner.response();
        assert_eq!(response.messages, []);
        assert_eq!(response.continuation_token, None);
        assert_eq!(response.operation_state, state);
    });
}

/// The id of the conversation or of the agent.
trait Owner {
    fn id(&mut self) -> &mut Option<String>;
}

impl Owner for ChatResponseUpdate {
    fn id(&mut self) -> &mut Option<String> {
        &mut self.conversation_id
    }
}

impl Owner for AgentResponseUpdate {
    fn id(&mut self) -> &mut Option<String> {
        &mut self.agent_id
    }
}

impl Owner for ChatResponse {
    fn id(&mut self) -> &mut Option<String> {
        &mut self.conversation_id
    }
}

impl Owner for AgentResponse {
    fn id(&mut self) -> &mut Option<String> {
        &mut self.agent_id
    }
}

fn set_owner(update: &mut impl Owner) {
    *update.id() = some("owner-1");
}

fn owner(response: &(impl Owner + Clone)) -> Option<String> {
    response.clone().id().clone()
}

#[test]
fn test_response_only_updates_preserve_reconstructed_messages() {
    for_both!(Response, Update, Joiner => {
        for with_content in [false, true] {
            let only = |key: &str| Update {
                additional_properties: Some(map(&json!({"provider": {key: true}}))),
                ..Update::default()
            };
            let mut updates = vec![only("before")];
            let mut expected = json!({"before": true, "after": true});
            if with_content {
                expected["between"] = json!(true);
                updates.push(Update { message_id: some("m1"), ..Update::text_part("Hello ") });
                updates.push(only("between"));
                updates.push(Update {
                    message_id: some("m1"),
                    ..Update::new(vec![Content::text("world")])
                });
            }
            updates.push(Update { finish_reason: Some(FinishReason::STOP), ..only("after") });

            let mut joiner = Joiner::new();
            for update in updates.clone() {
                joiner.push(update).unwrap();
            }
            for response in [Response::from_updates(updates).unwrap(), joiner.finish().unwrap()] {
                assert_eq!(response.additional_properties["provider"], expected);
                assert_eq!(response.finish_reason, Some(FinishReason::STOP));
                assert_eq!(response.messages.len(), usize::from(with_content));
                if with_content {
                    let message = &response.messages[0];
                    assert_eq!(message.text(), "Hello world");
                    assert_eq!(message.role, Role::ASSISTANT);
                    assert_eq!(message.message_id, some("m1"));
                }
            }
        }
    });
}

#[test]
fn test_agent_run_response_from_updates_uses_last_non_none_agent_id() {
    let updates =
        [some("first-agent"), some("source-agent"), None].map(|agent_id| AgentResponseUpdate {
            agent_id,
            ..AgentResponseUpdate::default()
        });
    let response = AgentResponse::from_updates(updates).unwrap();
    assert_eq!(response.agent_id, some("source-agent"));
}

#[test]
fn test_response_update_propagates_fields_and_metadata() {
    let response = ChatResponse::from_updates([ChatResponseUpdate {
        contents: vec![Content::text("hello")],
        role: Some(Role::ASSISTANT),
        author_name: some("bot"),
        response_id: some("rid"),
        message_id: some("mid"),
        conversation_id: some("cid"),
        model: some("model-x"),
        created_at: some("t0"),
        finish_reason: Some(FinishReason::STOP),
        additional_properties: Some(map(&json!({"k": "v"}))),
        ..ChatResponseUpdate::default()
    }])
    .unwrap();
    let expected = ChatResponse {
        response_id: some("rid"),
        conversation_id: some("cid"),
        model: some("model-x"),
        created_at: some("t0"),
        finish_reason: Some(FinishReason::STOP),
        additional_properties: map(&json!({"k": "v"})),
        ..ChatResponse::from(
            Message::assistant("hello")
                .with_author("bot")
                .with_id("mid"),
        )
    };
    assert_eq!(response, expected);
}

#[test]
fn test_response_metadata_merges_namespaces_with_incoming_values_winning() {
    let update = |text: &str, properties: Value| ChatResponseUpdate {
        additional_properties: Some(map(&properties)),
        ..ChatResponseUpdate::new(vec![Content::text(text)])
    };
    let response = ChatResponse::from_updates([
        update("one", json!({"openai": {"item_id": "old", "left": 1}})),
        update("two", json!({"openai": {"item_id": "new", "right": 2}})),
    ])
    .unwrap();
    assert_eq!(
        response.additional_properties["openai"],
        json!({"item_id": "new", "left": 1, "right": 2})
    );
}

#[test]
fn test_map_chat_to_agent_update_forwards_finish_reason() {
    let update = ChatResponseUpdate {
        finish_reason: Some(FinishReason::LENGTH),
        merge_mode: Some(MergeMode::Replace),
        ..ChatResponseUpdate::new(vec![Content::text("test")])
    };
    let update = AgentResponseUpdate::from_chat(update, Some("test_agent"));
    assert_eq!(update.finish_reason, Some(FinishReason::LENGTH));
    assert_eq!(update.author_name, some("test_agent"));
    assert_eq!(update.merge_mode, Some(MergeMode::Replace));
}

#[test]
fn test_process_update_propagates_finish_reason_to_agent_response() {
    let mut joiner = AgentResponseJoiner::from(AgentResponse::from(Message::assistant("test")));
    let update = AgentResponseUpdate {
        finish_reason: Some(FinishReason::STOP),
        ..AgentResponseUpdate::text_part("more text")
    };
    joiner.push(update).unwrap();
    assert_eq!(joiner.response().finish_reason, Some(FinishReason::STOP));
}

#[test]
fn test_process_update_does_not_overwrite_with_none() {
    let mut joiner = AgentResponseJoiner::from(AgentResponse {
        finish_reason: Some(FinishReason::LENGTH),
        ..AgentResponse::from(Message::assistant("test"))
    });
    joiner
        .push(AgentResponseUpdate::text_part("more text"))
        .unwrap();
    assert_eq!(joiner.response().finish_reason, Some(FinishReason::LENGTH));
}

#[test]
fn test_agent_response_model_survives_updates_and_serialization() {
    let update = |model: &str, text: &str| AgentResponseUpdate {
        model: some(model),
        ..AgentResponseUpdate::new(vec![Content::text(text)])
    };
    let updates = [
        update("first-model", "first"),
        update("final-model", "final"),
        AgentResponseUpdate::default(),
    ];
    let through_json = updates.map(|update| {
        serde_json::from_str::<AgentResponseUpdate>(&serde_json::to_string(&update).unwrap())
            .unwrap()
    });
    let response = AgentResponse::from_updates(through_json).unwrap();
    let restored: AgentResponse =
        serde_json::from_str(&serde_json::to_string(&response).unwrap()).unwrap();
    assert_eq!(restored.model, some("final-model"));
    let again = AgentResponse::from_updates(restored.to_updates()).unwrap();
    assert_eq!(again.model, some("final-model"));
    assert_eq!(
        serde_json::to_value(AgentResponse::default())
            .unwrap()
            .get("model"),
        None
    );
}

/// A whole answer that has a value in each field that updates carry.
fn whole_answer() -> ChatResponse {
    ChatResponse {
        response_id: some("resp-1"),
        conversation_id: some("conv-1"),
        model: some("model-1"),
        created_at: some("2024-01-01T00:00:00Z"),
        finish_reason: Some(FinishReason::STOP),
        continuation_token: Some(ContinuationToken(map(&json!({"token": "token-1"})))),
        usage_details: Some(
            UsageDetails::new()
                .with(UsageDetails::INPUT, 3)
                .with(UsageDetails::OUTPUT, 5),
        ),
        additional_properties: map(&json!({"custom": "value"})),
        ..ChatResponse::new(vec![
            Message::assistant("first").with_id("m1"),
            Message::tool(vec![Content::text("second")]).with_id("m2"),
        ])
    }
}

#[test]
fn test_chat_response_to_updates_carries_response_level_fields() {
    let response = whole_answer();
    let updates = response.to_updates();
    assert_eq!(updates.len(), 2);
    assert_eq!(ChatResponse::from_updates(updates).unwrap(), response);
}

#[test]
fn test_chat_response_to_updates_without_messages_still_carries_fields() {
    let response = ChatResponse {
        response_id: some("resp-1"),
        model: some("model-1"),
        finish_reason: Some(FinishReason::STOP),
        ..ChatResponse::default()
    };
    let expected = ChatResponseUpdate {
        role: Some(Role::ASSISTANT),
        response_id: some("resp-1"),
        model: some("model-1"),
        finish_reason: Some(FinishReason::STOP),
        ..ChatResponseUpdate::default()
    };
    assert_eq!(response.to_updates(), [expected]);
}

#[test]
fn test_agent_run_response_to_updates_carries_response_level_fields() {
    let response = AgentResponse {
        agent_id: some("agent-1"),
        ..whole_answer().into()
    };
    let updates = response.to_updates();
    assert_eq!(updates.len(), 2);
    assert_eq!(AgentResponse::from_updates(updates).unwrap(), response);
}

#[test]
fn test_agent_run_response_to_updates_without_messages_still_carries_fields() {
    let response = AgentResponse {
        response_id: some("resp-1"),
        agent_id: some("agent-1"),
        finish_reason: Some(FinishReason::STOP),
        ..AgentResponse::default()
    };
    let updates = response.to_updates();
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].response_id, some("resp-1"));
    assert_eq!(updates[0].agent_id, some("agent-1"));
    assert_eq!(updates[0].finish_reason, Some(FinishReason::STOP));
}
