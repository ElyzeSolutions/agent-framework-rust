//! The service keeps the start of a request in a cache. So the same input gives the same bytes, and there are at most four marks.

use agent_framework_core::transcript::{Entry, Origin};
use agent_framework_core::types::{Content, Message, ReasoningContent};
use agent_framework_core::{ChatOptions, ChatRequest, Tool};
use serde_json::{Value, json};

use crate::requests::{assistant, client, list, open, tool_message, with_tools};

fn tool(name: &str) -> Tool {
    let schema = json!({"type": "object", "properties": {"b": {"type": "string"}, "a": {}}});
    Tool::declaration(name, "Finds it.", schema)
}

/// A request in which the program put a cache point after each of these messages.
fn with_points(messages: Vec<Message>, options: ChatOptions) -> ChatRequest {
    let mut request = ChatRequest::new(Vec::new(), options);
    for message in messages {
        let mut entry = Entry::new(message, Origin::Input);
        entry.marks.cache_point = true;
        request.messages.entries_mut().push(entry);
    }
    request
}

/// The numbers of the messages with a mark at their last block.
fn marked(request: &ChatRequest) -> Vec<usize> {
    let body = client().prepare(request).unwrap();
    let messages = body.messages.iter().enumerate();
    let is_marked = |message: &Value| {
        let blocks = list(&message["content"]);
        blocks.last().unwrap()["cache_control"] == json!({"type": "ephemeral"})
    };
    messages
        .filter(|(_, message)| is_marked(message))
        .map(|(number, _)| number)
        .collect()
}

fn users(count: usize) -> Vec<Message> {
    (0..count)
        .map(|number| Message::user(format!("text {number}")))
        .collect()
}

#[test]
fn the_last_four_cache_points_count() {
    assert_eq!(marked(&with_points(users(6), <_>::default())), [2, 3, 4, 5]);
}

#[test]
fn marks_of_the_program_use_the_same_four() {
    let mut options = open(json!({"cache_control": {"type": "ephemeral"}}));
    options.instructions = Some(agent_framework_core::Instructions::Parts(vec![
        json!({"type": "text", "text": "Rules", "cache_control": {"type": "ephemeral"}}),
    ]));
    assert_eq!(marked(&with_points(users(6), options)), [4, 5]);
}

/// The service refuses a mark on a thinking block.
#[test]
fn a_thinking_block_gets_no_mark() {
    let thinking = Content::from(ReasoningContent {
        text: Some("hm".to_owned()),
        protected_data: Some("signature".to_owned()),
        ..ReasoningContent::default()
    });
    let messages = vec![
        Message::user("hi"),
        assistant(vec![Content::text("yes"), thinking]),
        Message::user("go on"),
    ];
    let body = client()
        .prepare(&with_points(messages, <_>::default()))
        .unwrap();
    let blocks = list(&body.messages[1]["content"]);
    assert_eq!(blocks[0]["cache_control"], json!({"type": "ephemeral"}));
    assert_eq!(blocks[1].get("cache_control"), None);
}

fn request() -> ChatRequest {
    let mut options = with_tools(vec![tool("one"), tool("two").deferred()]);
    let metadata = (0..20).map(|number| (format!("key_{number}"), number.to_string().into()));
    options.metadata = metadata.collect();
    options.instructions = Some("Be short.".into());
    let messages = vec![
        Message::user("Where is it?"),
        assistant(vec![Content::function_call("call_1", "one", "{}")]),
        tool_message(vec![Content::function_result("call_1", "here")]),
    ];
    ChatRequest::new(messages, options)
}

#[test]
fn the_same_input_gives_the_same_bytes() {
    let bytes = || client().prepare(&request()).unwrap().to_bytes().unwrap();
    let first = bytes();
    for _ in 0..5 {
        assert_eq!(bytes(), first);
    }
}

#[test]
fn a_longer_conversation_keeps_the_start() {
    let mut request = request();
    let short = client().prepare(&request).unwrap().to_bytes().unwrap();
    request.messages.push(Message::assistant("There."));
    request.messages.push(Message::user("Thanks."));
    let long = client().prepare(&request).unwrap().to_bytes().unwrap();
    assert!(long.starts_with(short.strip_suffix(b"]}").unwrap()));
}
