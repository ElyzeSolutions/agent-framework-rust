use agent_framework_core::types::{ChatResponse, ChatResponseUpdate, Content};

#[test]
fn to_chat_response_async_resolves_conversation_id_as_last_non_null_wins_async() {
    let update = |text: &str, id: Option<&str>| ChatResponseUpdate {
        conversation_id: id.map(str::to_owned),
        ..ChatResponseUpdate::new(vec![Content::text(text)])
    };
    let updates = [
        update("a", Some("first")),
        update("b", None),
        update("c", Some("second")),
        update("d", None),
    ];
    let response = ChatResponse::from_updates(updates).unwrap();
    assert_eq!(response.conversation_id.as_deref(), Some("second"));
}
