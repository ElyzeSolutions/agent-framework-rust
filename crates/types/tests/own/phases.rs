//! What a text of the model is for.

use agent_framework_types::{
    AgentResponseUpdate, ChatResponse, ChatResponseUpdate, Content, Message, Phase,
};
use serde_json::{Value, json};

fn stored(message: &Message) -> Value {
    serde_json::to_value(message).unwrap()
}

#[test]
fn a_stored_message_keeps_its_phase() {
    for name in ["commentary", "final_answer", "new_in_2027"] {
        let mut message = Message::assistant("I look at the files.");
        message.set_phase(&Phase::from(name));
        let line = stored(&message);
        // Python refuses a message with an unknown field, so the phase is an open property.
        assert_eq!(line["additional_properties"], json!({"_phase": name}));
        let restored: Message = serde_json::from_value(line.clone()).unwrap();
        assert_eq!(restored.phase().unwrap(), name);
        assert_eq!(stored(&restored), line);
    }
}

#[test]
fn a_missing_phase_stays_missing() {
    let line = stored(&Message::assistant("Hello"));
    assert_eq!(line["additional_properties"], json!({}));
    let restored: Message = serde_json::from_value(line).unwrap();
    assert_eq!(restored.phase(), None);
    let update = serde_json::to_value(ChatResponseUpdate::text_part("Hello")).unwrap();
    assert_eq!(update.get("phase"), None);
}

#[test]
fn the_messages_of_a_stream_keep_their_phases() {
    let text = |id: &str, phase: Phase, text: &str| ChatResponseUpdate {
        message_id: Some(id.to_owned()),
        phase: Some(phase),
        ..ChatResponseUpdate::text_part(text)
    };
    let updates = [
        text("m1", Phase::COMMENTARY, "I look"),
        text("m1", Phase::COMMENTARY, " at it."),
        ChatResponseUpdate::new(vec![Content::function_call("c", "look", "{}")]),
        text("m2", Phase::FINAL_ANSWER, "Done."),
    ];
    let for_reader = AgentResponseUpdate::from(updates[0].clone());
    assert_eq!(for_reader.phase, Some(Phase::COMMENTARY));
    let answer = ChatResponse::from_updates(updates).unwrap();
    let phases: Vec<_> = answer.messages.iter().map(Message::phase).collect();
    assert_eq!(phases, [Some(Phase::COMMENTARY), Some(Phase::FINAL_ANSWER)]);
    let again = ChatResponse::from_updates(answer.to_updates()).unwrap();
    assert_eq!(again.messages, answer.messages);
}
