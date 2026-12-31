use agent_framework_core::types::{Content, Raw, Role};
use agent_framework_media::realtime::RealtimeItem;

#[test]
fn constructor_with_contents_only_props_defaulted() {
    let item = RealtimeItem::new(vec![Content::text("Hello")]);
    assert_eq!(item.contents, [Content::text("Hello")]);
    assert_eq!((item.id, item.role), (None, None));
    assert!(item.raw.is_empty());
}

#[test]
fn constructor_with_all_args_props_roundtrip() {
    let contents = vec![Content::text("Hello"), Content::text("World")];
    let item = RealtimeItem::new(contents.clone())
        .with_id("item_123")
        .with_role(Role::USER);
    assert_eq!(item.contents, contents);
    assert_eq!(item.id.as_deref(), Some("item_123"));
    assert_eq!(item.role, Some(Role::USER));
}

#[test]
fn properties_roundtrip() {
    let mut item = RealtimeItem::new(vec![Content::text("Initial")]);
    item.id = Some("new_id".to_owned());
    item.role = Some(Role::ASSISTANT);
    item.contents = vec![Content::text("Updated")];
    item.raw = Raw::new("raw_data");
    let expected = RealtimeItem::new(vec![Content::text("Updated")])
        .with_id("new_id")
        .with_role(Role::ASSISTANT);
    assert_eq!(item, expected);
    assert_eq!(item.raw.get::<&str>(), Some(&"raw_data"));
}

#[test]
fn constructor_with_function_content_no_id_or_role() {
    let call = Content::function_call("call_1", "myFunc", "{}");
    let item = RealtimeItem::new(vec![call]);
    assert_eq!((item.id, item.role), (None, None));
    assert_eq!(item.contents.len(), 1);
    assert!(item.contents[0].as_function_call().is_some());
}
