//! Where a streamed text belongs.

use agent_framework_types::{
    AgentResponseUpdate, ChatResponse, ChatResponseUpdate, Content, TextPlace, TextState,
};
use serde_json::json;

/// A stream with a text, a call and another text.
fn updates() -> Vec<ChatResponseUpdate> {
    let at = |place: TextPlace, text: &str| ChatResponseUpdate {
        message_id: Some(place.item_id.clone()),
        place: Some(place),
        ..ChatResponseUpdate::text_part(text)
    };
    let (first, second) = (TextPlace::new("m1", 0), TextPlace::new("m2", 0));
    vec![
        at(first.clone(), "I look"),
        at(first.clone(), " at it."),
        ChatResponseUpdate {
            place: Some(first.done()),
            ..ChatResponseUpdate::default()
        },
        ChatResponseUpdate::new(vec![Content::function_call("c", "look", "{}")]),
        at(second.clone(), "Done"),
        at(second.done(), "."),
    ]
}

#[test]
fn a_reader_finds_the_end_of_each_text_before_the_next_one_starts() {
    let mut open: Option<String> = None;
    let mut seen = Vec::new();
    for update in updates().into_iter().map(AgentResponseUpdate::from) {
        let Some(place) = update.place else {
            assert_eq!(open, None, "a call comes after the end of the text");
            seen.push("call".to_owned());
            continue;
        };
        let item = open.take().unwrap_or_else(|| place.item_id.clone());
        assert_eq!(item, place.item_id);
        match place.state {
            TextState::Open => open = Some(item),
            TextState::Done => seen.push(item),
        }
    }
    assert_eq!(
        (open, seen),
        (None, vec!["m1".into(), "call".into(), "m2".into()])
    );
}

#[test]
fn a_place_changes_nothing_in_the_answer() {
    let without = updates().into_iter().map(|update| ChatResponseUpdate {
        place: None,
        ..update
    });
    let answer = ChatResponse::from_updates(updates()).unwrap();
    assert_eq!(answer, ChatResponse::from_updates(without).unwrap());
    assert_eq!(answer.text(), "I look at it.\nDone.");
}

#[test]
fn a_place_is_in_json_only_when_it_is_known() {
    let mut place = TextPlace::new("m1", 2);
    let update = |place: &TextPlace| ChatResponseUpdate {
        place: Some(place.clone()),
        ..ChatResponseUpdate::default()
    };
    let line = serde_json::to_value(update(&place)).unwrap();
    assert_eq!(
        line["place"],
        json!({"item_id": "m1", "part": 2, "state": "open"})
    );
    place.model_call = Some(3);
    let line = serde_json::to_value(update(&place.clone().done())).unwrap();
    assert_eq!(line["place"]["model_call"], 3);
    let restored: ChatResponseUpdate = serde_json::from_value(line).unwrap();
    assert_eq!(restored, update(&place.done()));
    let line = serde_json::to_value(ChatResponseUpdate::text_part("a")).unwrap();
    assert_eq!(line.get("place"), None);
}
