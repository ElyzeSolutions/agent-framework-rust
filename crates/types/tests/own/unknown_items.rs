//! An item of a provider that this version does not know goes through a store unchanged.

use agent_framework_types::{Content, ContentKind, JsonMap, Message, OtherContent, Role};
use serde_json::json;

#[test]
fn an_unknown_item_keeps_its_place_and_its_bytes_in_a_store() {
    // The names `exception` and `items`, a `null` and a long number have a special meaning elsewhere.
    let item = json!({
        "type": "new_item_2027", "id": "ni_1", "exception": "kept", "nothing": null,
        "items": [{"type": "text", "exception": "kept"}], "count": 9_007_199_254_740_993_u64, "share": 0.1,
    });
    let unknown = OtherContent {
        type_name: "new_item_2027".to_owned(),
        fields: JsonMap::new(),
    };
    let unknown = Content::from(unknown).with_property("openai", json!({"item": item}));
    let contents = vec![Content::text("before"), unknown, Content::text("after")];
    let message = Message::new(Role::ASSISTANT, contents);

    let first = serde_json::to_string(&message).unwrap();
    let restored: Message = serde_json::from_str(&first).unwrap();
    assert_eq!(serde_json::to_string(&restored).unwrap(), first);
    assert_eq!(restored, message);
    let [_, middle, _] = restored.contents.as_slice() else {
        panic!("{restored:?}")
    };
    assert!(
        matches!(&middle.kind, ContentKind::Other(other) if other.type_name == "new_item_2027")
    );
    let kept = &middle.additional_properties["openai"]["item"];
    assert_eq!(
        serde_json::to_string(kept).unwrap(),
        serde_json::to_string(&item).unwrap()
    );
}
