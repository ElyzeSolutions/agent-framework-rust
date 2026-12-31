//! What a manager knows.

use agent_framework_core::types::Message;
use agent_framework_orchestrations::{MagenticContext, TeamMember};

fn context() -> MagenticContext {
    let alice = TeamMember {
        name: "Alice".to_owned(),
        description: "Researcher".to_owned(),
    };
    MagenticContext::new("task", [alice])
}

#[test]
fn test_magentic_context_reset_behavior() {
    let mut context = context();
    context.add([Message::assistant("draft")]);
    context.stall_count = 2;
    context.reset();
    assert!(context.chat_history.is_empty());
    assert_eq!((context.stall_count, context.reset_count), (0, 1));
}

#[test]
fn test_magentic_context_no_duplicate_on_reset() {
    let mut context = context();
    let answers = ["response1", "response2"].map(Message::assistant);
    context.add(answers);
    assert_eq!(context.chat_history.len(), 2);
    context.reset();
    assert_eq!(context.chat_history.len(), 0);
    context.add([Message::assistant("new_response")]);
    assert_eq!(context.chat_history.len(), 1);
}
