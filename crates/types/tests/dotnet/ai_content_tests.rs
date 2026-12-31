//! `Contents/AIContentTests.cs`

use agent_framework_types::{Content, Message, Role, UsageDetails};
use serde_json::{from_value, json, to_value};

use crate::support::{calls, come_back, is_content, results};

/// A content of a kind that this version does not know.
#[test]
fn serialization_roundtrips() {
    let content: Content = from_value(json!({"type": "new_kind", "a": 1})).unwrap();
    is_content(content, json!({"type": "new_kind", "a": 1}));
}

#[test]
fn serialization_derived_types_roundtrips() {
    let mut contents = vec![
        Content::text("a"),
        Content::reasoning("b"),
        Content::data([1, 2, 3], "image/png"),
        Content::uri("https://example.com/a.png", Some("image/png")).unwrap(),
        Content::error("c"),
        Content::hosted_file("file"),
        Content::hosted_vector_store("store"),
        Content::usage(UsageDetails::new().with(UsageDetails::INPUT, 1)),
        Content::consent_request("https://example.com/consent"),
    ];
    contents.extend(calls());
    contents.extend(results());
    let request = Content::approval_request("r", calls().remove(0));
    contents.push(request.to_approval_response(true).unwrap());
    contents.push(request);
    come_back(&contents);

    let message = Message::new(Role::ASSISTANT, contents);
    let read: Message = from_value(to_value(&message).unwrap()).unwrap();
    assert_eq!(read, message);
}
