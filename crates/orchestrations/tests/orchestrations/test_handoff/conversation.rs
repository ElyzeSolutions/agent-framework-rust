//! What the other agents see.

use agent_framework_core::types::{Content, Message, Role};
use agent_framework_orchestrations::clean_conversation;

#[test]
fn test_clean_conversation_for_handoff_keeps_text_only_history() {
    let call = |id: &str, name: &str| Content::function_call(id, name, "{}");
    let first = || call("handoff-call-1", "handoff_to_refund_agent");
    let said = "Triage Agent: Routing you to Refund.";
    let yes = Content::approval_response("approval-1", true, Some(first()));
    let conversation = [
        Message::user("My order arrived damaged."),
        Message::new(Role::ASSISTANT, vec![first(), Content::text(said)]),
        Message::tool(vec![Content::function_result("handoff-call-1", "ok")]),
        Message::new(Role::USER, vec![yes]),
        Message::new(
            Role::ASSISTANT,
            vec![call("handoff-call-2", "handoff_to_order_agent")],
        ),
    ];
    let cleaned = clean_conversation(conversation);
    let lines = crate::helpers::lines(&cleaned);
    let lines: Vec<_> = lines
        .iter()
        .map(|(role, text)| (&**role, &**text))
        .collect();
    let user = ("user", "My order arrived damaged.");
    assert_eq!(lines, [user, ("assistant", said)]);
}

#[test]
fn test_clean_conversation_for_handoff_preserves_user_multimodal_content() {
    let said = "Triage Agent: Routing you to Refund.";
    let parts = [
        Content::text("My order arrived damaged, see the attached photos."),
        Content::uri("https://example.com/damage.png", Some("image/png")).unwrap(),
        Content::data(b"\x89PNG-fake", "image/png"),
        Content::hosted_file("file-abc123"),
        Content::hosted_vector_store("vs-xyz789"),
    ];
    let call = Content::function_call("handoff-call-1", "handoff_to_refund_agent", "{}");
    let picture = Content::uri("https://example.com/generated.png", Some("image/png")).unwrap();
    let conversation = [
        Message::new(Role::USER, parts.to_vec()),
        Message::new(Role::ASSISTANT, vec![Content::text(said), picture, call]),
        Message::tool(vec![Content::function_result("handoff-call-1", "ok")]),
    ];
    let cleaned = clean_conversation(conversation);
    assert_eq!(cleaned.len(), 2);
    assert_eq!(cleaned[0].contents, parts);
    assert_eq!(cleaned[1].role, Role::ASSISTANT);
    assert_eq!(cleaned[1].contents, [Content::text(said)]);
}
