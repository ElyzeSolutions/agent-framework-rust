//! From the updates of an agent to its answer.

use agent_framework_types::{AgentResponse, AgentResponseUpdate, Content, Role, UsageDetails};
use serde_json::json;

use crate::map;

/// An update without a role and without ids.
fn part(content: Content) -> AgentResponseUpdate {
    AgentResponseUpdate::new(vec![content])
}

fn text(text: &str) -> AgentResponseUpdate {
    part(Content::text(text))
}

fn usage(input: i64, output: i64) -> AgentResponseUpdate {
    let usage = UsageDetails::new().with(UsageDetails::INPUT, input);
    part(Content::usage(usage.with(UsageDetails::OUTPUT, output)))
}

/// The date is the last one, as in Python. .NET takes the first one.
#[test]
fn to_agent_response_successfully_creates_response_async() {
    let response = AgentResponse::from_updates([
        AgentResponseUpdate {
            response_id: Some("someResponse".into()),
            message_id: Some("12345".into()),
            created_at: Some("2024-02-03T04:05:06Z".into()),
            agent_id: Some("agentId".into()),
            ..AgentResponseUpdate::text_part("Hello")
        },
        AgentResponseUpdate {
            role: Some(Role::from("human")),
            author_name: Some("Someone".into()),
            additional_properties: Some(map(json!({"a": "b"}))),
            ..text(", ")
        },
        AgentResponseUpdate {
            created_at: Some("2025-02-03T04:05:06Z".into()),
            additional_properties: Some(map(json!({"c": "d"}))),
            ..text("world!")
        },
        usage(1, 2),
        usage(4, 5),
    ])
    .unwrap();
    assert_eq!(response.agent_id.as_deref(), Some("agentId"));
    assert_eq!(response.response_id.as_deref(), Some("someResponse"));
    let date = response.created_at.as_deref();
    assert_eq!(date, Some("2025-02-03T04:05:06Z"));
    let expected = map(json!({"a": "b", "c": "d"}));
    assert_eq!(response.additional_properties, expected);
    let expected = usage(5, 7).contents.remove(0);
    assert_eq!(response.usage_details.as_ref(), expected.as_usage());

    let [first, second] = &response.messages[..] else {
        panic!("{:?}", response.messages);
    };
    assert_eq!(first.message_id.as_deref(), Some("12345"));
    assert_eq!(first.role, Role::ASSISTANT);
    assert_eq!(first.author_name, None);
    assert!(first.additional_properties.is_empty());
    assert_eq!(first.contents, [Content::text("Hello")]);
    assert_eq!(second.message_id, None);
    assert_eq!(second.role, Role::from("human"));
    assert_eq!(second.author_name.as_deref(), Some("Someone"));
    assert_eq!(second.contents, [Content::text(", world!")]);
    assert_eq!(response.text(), "Hello\n, world!");
}

#[test]
fn to_agent_response_coalesces_text_content_and_text_reasoning_content_separately_async() {
    let reasoning = |text: &str| part(Content::reasoning(text));
    let updates = [
        text("A"),
        text("B"),
        text("C"),
        reasoning("D"),
        reasoning("E"),
        reasoning("F"),
        text("G"),
        text("H"),
        reasoning("I"),
        reasoning("J"),
        text("K"),
        reasoning("L"),
        text("M"),
        text("N"),
        reasoning("O"),
        reasoning("P"),
    ];
    let response = AgentResponse::from_updates(updates).unwrap();
    assert_eq!(response.messages.len(), 1);
    let expected = [
        Content::text("ABC"),
        Content::reasoning("DEF"),
        Content::text("GH"),
        Content::reasoning("IJ"),
        Content::text("K"),
        Content::reasoning("L"),
        Content::text("MN"),
        Content::reasoning("OP"),
    ];
    assert_eq!(response.messages[0].contents, expected);
}

#[test]
fn to_agent_response_uses_content_extracted_from_contents_async() {
    let usage = UsageDetails::new().with(UsageDetails::TOTAL, 42);
    let end = part(Content::usage(usage.clone()));
    let updates = [text("Hello, "), text("world!"), end];
    let response = AgentResponse::from_updates(updates).unwrap();
    assert_eq!(response.usage_details, Some(usage));
    assert_eq!(response.messages.len(), 1);
    assert_eq!(
        response.messages[0].contents,
        [Content::text("Hello, world!")]
    );
}
