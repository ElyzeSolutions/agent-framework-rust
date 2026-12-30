//! Where one message ends and the next one begins.

use agent_framework_types::{
    AgentResponse, AgentResponseUpdate, ChatResponse, ChatResponseJoiner, ChatResponseUpdate,
    Content, MergeMode, Message, Role,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{data, for_both, some, uri, with_raw};

fn part(id: &str, content: Content) -> ChatResponseUpdate {
    ChatResponseUpdate {
        message_id: some(id),
        ..ChatResponseUpdate::new(vec![content])
    }
}

fn text(id: &str, text: &str) -> ChatResponseUpdate {
    part(id, Content::text(text))
}

fn agent(author: Option<&str>, text: &str) -> AgentResponseUpdate {
    AgentResponseUpdate {
        author_name: author.map(str::to_owned),
        ..AgentResponseUpdate::text_part(text)
    }
}

/// The authors and texts of all messages.
fn authors(messages: &[Message]) -> Vec<(Option<&str>, String)> {
    messages
        .iter()
        .map(|message| (message.author_name.as_deref(), message.text()))
        .collect()
}

#[test]
fn test_chat_response_updates_to_chat_response_one() {
    let updates = [text("1", "I'm doing well, "), text("1", "thank you!")];
    let response = ChatResponse::from_updates(updates).unwrap();
    assert_eq!(response.text(), "I'm doing well, thank you!");
    assert_eq!(response.messages.len(), 1);
    assert_eq!(response.messages[0].contents.len(), 1);
    assert_eq!(response.messages[0].message_id, some("1"));
}

#[test]
fn test_chat_response_updates_to_chat_response_two() {
    let updates = [text("1", "I'm doing well, "), text("2", "thank you!")];
    let response = ChatResponse::from_updates(updates).unwrap();
    assert_eq!(response.text(), "I'm doing well, \nthank you!");
    let ids: Vec<_> = response
        .messages
        .iter()
        .map(|message| message.message_id.clone())
        .collect();
    assert_eq!(ids, [some("1"), some("2")]);
}

#[test]
fn test_response_update_replace_replaces_logical_message_contents() {
    for_both!(Response, Update, Joiner => {
        let first = Update {
            message_id: some("message-1"),
            contents: vec![Content::text("old"), uri("https://example.com/old")],
            ..Update::text_part("")
        };
        let second = Update {
            contents: vec![uri("https://example.com/new"), data("data:;base64,bmV3")],
            merge_mode: Some(MergeMode::Replace),
            ..first.clone()
        };
        let response = Response::from_updates([first, second.clone()]).unwrap();
        assert_eq!(response.messages.len(), 1);
        let types: Vec<_> = response.messages[0].contents.iter().map(Content::type_name).collect();
        assert_eq!(types, ["uri", "data"]);

        let written = serde_json::to_value(&second).unwrap();
        assert_eq!(written["merge_mode"], "replace");
        assert_eq!(serde_json::from_value::<Update>(written).unwrap(), second);
    });
}

#[test]
fn test_response_update_rejects_invalid_merge_mode() {
    for_both!(Response, Update, Joiner => {
        let error = serde_json::from_value::<Update>(json!({"merge_mode": "invalid"})).unwrap_err();
        assert!(error.to_string().contains("invalid"), "{error}");
    });
}

#[test]
fn test_chat_response_updates_to_chat_response_multiple() {
    let updates = [
        text("1", "I'm doing well, "),
        part("1", Content::reasoning("Additional context")),
        text("1", "thank you!"),
    ];
    let response = ChatResponse::from_updates(updates).unwrap();
    assert_eq!(response.messages.len(), 1);
    assert_eq!(response.text(), "I'm doing well,  thank you!");
    assert_eq!(response.messages[0].contents.len(), 3);
    assert_eq!(response.messages[0].message_id, some("1"));
}

#[test]
fn test_chat_response_updates_to_chat_response_multiple_multiple() {
    let updates = [
        part(
            "1",
            with_raw(Content::text("I'm doing well, "), &["I'm doing well, "]),
        ),
        text("1", "thank you!"),
        part("1", Content::reasoning("Additional context")),
        text("1", "More context"),
        text("1", "Final part"),
    ];
    let response = ChatResponse::from_updates(updates).unwrap();
    assert_eq!(response.messages.len(), 1);
    let message = &response.messages[0];
    assert_eq!(message.message_id, some("1"));
    assert!(message.contents[0].raw.is_empty());
    assert_eq!(
        message.contents,
        [
            Content::text("I'm doing well, thank you!"),
            Content::reasoning("Additional context"),
            Content::text("More contextFinal part"),
        ]
    );
    assert_eq!(
        response.text(),
        "I'm doing well, thank you! More contextFinal part"
    );
}

/// Joins updates one after the other, as they arrive from a stream.
fn from_stream(updates: impl Iterator<Item = ChatResponseUpdate>) -> ChatResponse {
    let mut joiner = ChatResponseJoiner::new();
    for update in updates {
        joiner.push(update).unwrap();
    }
    joiner.finish().unwrap()
}

const SPLIT: [&str; 2] = [r#"{ "respon"#, r#"se": "Hello" }"#];

#[derive(Debug, PartialEq, Deserialize)]
struct Output {
    response: String,
}

#[test]
fn test_chat_response_from_async_generator() {
    let response = from_stream(["Hello", " world"].iter().map(|part| text("1", part)));
    assert_eq!(response.text(), "Hello world");
}

#[test]
fn test_chat_response_from_async_generator_output_format() {
    let response = from_stream(SPLIT.iter().map(|part| text("1", part)));
    assert_eq!(response.text(), r#"{ "response": "Hello" }"#);
    assert_eq!(
        response.parse().unwrap(),
        Some(Output {
            response: "Hello".to_owned()
        })
    );
}

#[test]
fn test_chat_response_from_async_generator_output_format_in_method() {
    let response = from_stream(SPLIT.iter().map(|part| text("1", part)));
    assert_eq!(response.text(), r#"{ "response": "Hello" }"#);
    let value = response.parse::<Output>().unwrap().unwrap();
    assert_eq!(value.response, "Hello");
}

#[test]
fn test_chat_response_from_async_generator_mapping_response_format() {
    let response = from_stream(SPLIT.iter().map(|part| text("1", part)));
    assert_eq!(response.text(), r#"{ "response": "Hello" }"#);
    assert_eq!(
        response.parse::<Value>().unwrap(),
        Some(json!({"response": "Hello"}))
    );
}

#[test]
fn test_chat_response_from_streaming_updates_parses_final_assistant_message() {
    let with_role = |role: Role, update: ChatResponseUpdate| ChatResponseUpdate {
        role: Some(role),
        ..update
    };
    let skill = r#"{"skill_name": "building-permit-compliance"}"#;
    let output = "tool output is not structured JSON";
    let response = ChatResponse::from_updates([
        with_role(Role::ASSISTANT, text("skill-message", skill)),
        with_role(Role::ASSISTANT, text("final-message", r#"{"respon"#)),
        text("final-message", r#"se": "Hello"}"#),
        with_role(Role::TOOL, text("tool-message", output)),
    ])
    .unwrap();
    let roles: Vec<_> = response
        .messages
        .iter()
        .map(|message| message.role.as_str())
        .collect();
    assert_eq!(roles, ["assistant", "assistant", "tool"]);
    assert_eq!(
        response.parse().unwrap(),
        Some(Output {
            response: "Hello".to_owned()
        })
    );
}

#[test]
fn test_agent_run_response_from_updates() {
    let update = AgentResponseUpdate::text_part("Test content");
    let response = AgentResponse::from_updates([update.clone(), update]).unwrap();
    assert_eq!(response.messages.len(), 1);
    assert_eq!(response.text(), "Test contentTest content");
}

#[test]
fn test_agent_run_response_from_async_generator() {
    let mut joiner = agent_framework_types::AgentResponseJoiner::new();
    for part in ["A", "B"] {
        joiner
            .push(AgentResponseUpdate::new(vec![Content::text(part)]))
            .unwrap();
    }
    assert_eq!(joiner.finish().unwrap().text(), "AB");
}

#[test]
fn test_empty_message_header_is_preserved() {
    for_both!(Response, Update, Joiner => {
        let empty = Update::default();
        let tool = Update { role: Some(Role::TOOL), ..empty.clone() };
        let writer = Update { author_name: some("writer"), ..empty.clone() };
        let with_id = Update { message_id: some("m1"), ..empty };
        let expected = [
            Message::tool(Vec::new()),
            Message::new(Role::ASSISTANT, Vec::new()).with_author("writer"),
            Message::new(Role::ASSISTANT, Vec::new()).with_id("m1"),
        ];
        for (update, message) in [tool, writer, with_id].into_iter().zip(expected) {
            let mut joiner = Joiner::new();
            joiner.push(update).unwrap();
            assert_eq!(joiner.response().messages, [message]);
        }
    });
}

#[test]
fn test_empty_replacement_still_clears_message() {
    for_both!(Response, Update, Joiner => {
        let replace = Update { merge_mode: Some(MergeMode::Replace), ..Update::default() };
        let mut joiner = Joiner::from(Response::from(Message::assistant("old").with_id("m1")));
        joiner.push(replace.clone()).unwrap();
        let empty = Message::new(Role::ASSISTANT, Vec::new()).with_id("m1");
        assert_eq!(joiner.response().messages, [empty]);

        let old = Update { message_id: some("m1"), ..Update::new(vec![Content::text("old")]) };
        assert_eq!(Response::from_updates([old, replace]).unwrap().messages, []);
    });
}

#[test]
fn test_from_updates_starts_new_message_when_author_changes() {
    for_both!(Response, Update, Joiner => {
        let by = |author: Option<&str>, text: &str| Update {
            author_name: author.map(str::to_owned),
            ..Update::text_part(text)
        };
        let updates = [
            by(Some("writer"), "Draft "),
            by(None, "text."),
            by(Some("reviewer"), "Looks good."),
        ];
        let response = Response::from_updates(updates).unwrap();
        assert_eq!(
            authors(&response.messages),
            [
                (Some("writer"), "Draft text.".to_owned()),
                (Some("reviewer"), "Looks good.".to_owned()),
            ]
        );
    });
}

#[test]
fn test_from_updates_keeps_one_message_when_author_is_first_set() {
    let updates = [agent(None, "Hello "), agent(Some("writer"), "world")];
    let response = AgentResponse::from_updates(updates).unwrap();
    assert_eq!(
        authors(&response.messages),
        [(Some("writer"), "Hello world".to_owned())]
    );
}

#[test]
fn test_from_updates_starts_new_message_for_interleaved_authors() {
    let updates = [("alpha", "A1"), ("beta", "B1"), ("alpha", "A2")];
    let updates = updates.map(|(author, text)| agent(Some(author), text));
    let response = AgentResponse::from_updates(updates).unwrap();
    assert_eq!(
        authors(&response.messages),
        [
            (Some("alpha"), "A1".to_owned()),
            (Some("beta"), "B1".to_owned()),
            (Some("alpha"), "A2".to_owned()),
        ]
    );
}

#[test]
fn test_from_updates_starts_new_message_for_authors_sharing_a_message_id() {
    let updates = [("alpha", "Hi"), ("beta", "Yo")].map(|(author, text)| AgentResponseUpdate {
        message_id: some("m1"),
        ..agent(Some(author), text)
    });
    let response = AgentResponse::from_updates(updates).unwrap();
    assert_eq!(
        authors(&response.messages),
        [
            (Some("alpha"), "Hi".to_owned()),
            (Some("beta"), "Yo".to_owned())
        ]
    );
    assert!(
        response
            .messages
            .iter()
            .all(|message| message.message_id == some("m1"))
    );
}
