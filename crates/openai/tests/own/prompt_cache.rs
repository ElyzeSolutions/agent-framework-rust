//! The service keeps the start of a request in a cache, so the same input must always give the same bytes.

use std::sync::Arc;

use agent_framework_core::transcript::{Entry, Origin};
use agent_framework_core::types::{Content, JsonMap, Message};
use agent_framework_core::{ChatOptions, ChatRequest, Tool, ToolGroup};
use agent_framework_openai::request::WebSearch;
use serde_json::{Value, json};

use crate::requests::{assistant, body, client, entries, list, user, with_tools};

fn tool(name: &str) -> Tool {
    let schema = json!({
        "type": "object",
        "required": ["city"],
        "properties": {"city": {"type": "string"}, "a": {"$ref": "#/$defs/a"}},
        "$defs": {"a": {"type": "object", "properties": {"z": {}, "b": {}}}},
    });
    Tool::declaration(name, "Finds it.", schema)
}

fn request() -> ChatRequest {
    let messages = vec![
        Message::user("Where is it?"),
        assistant(vec![Content::function_call("call_1", "one", "{}")]),
        Message::tool(vec![Content::function_result("call_1", "here")]),
    ];
    let mut options = with_tools(vec![
        tool("one"),
        tool("two").deferred(),
        tool("three").with_group(ToolGroup::new("crm", "Customers.")),
        WebSearch::default().into(),
    ]);
    options.metadata = (0..20)
        .map(|number| (format!("key_{number}"), number.to_string().into()))
        .collect();
    options.store = Some(false);
    options.instructions = Some("Be short.".into());
    ChatRequest::new(messages, options)
}

#[test]
fn the_same_input_gives_the_same_bytes() {
    let bytes = |client: &agent_framework_openai::client::OpenAiChatClient| {
        client.prepare(&request()).unwrap().to_bytes().unwrap()
    };
    let client = client();
    let first = bytes(&client);
    for _ in 0..5 {
        assert_eq!(bytes(&client), first);
        assert_eq!(bytes(&crate::requests::client()), first);
    }
}

/// What changes with each turn is at the end. So the start stays the same.
#[test]
fn a_longer_conversation_keeps_the_start() {
    let client = client();
    let mut request = request();
    let short = client.prepare(&request).unwrap().to_bytes().unwrap();
    request.messages.push(Message::assistant("There."));
    request.messages.push(Message::user("Thanks."));
    let long = client.prepare(&request).unwrap().to_bytes().unwrap();
    let start = short.strip_suffix(b"]}").unwrap();
    assert!(long.starts_with(start));
}

/// The order of the keys in the schema of a caller says nothing.
#[test]
fn the_order_of_keys_in_a_schema_does_not_change_the_bytes() {
    let one = r#"{"type": "object", "properties": {"a": {"type": "string", "title": "A"}}}"#;
    let two = r#"{"properties": {"a": {"title": "A", "type": "string"}}, "type": "object"}"#;
    let [one, two] = [one, two].map(|schema| {
        let schema: Value = serde_json::from_str(schema).unwrap();
        let options = with_tools(vec![Tool::declaration("find", "", schema)]);
        let request = ChatRequest::new(vec![Message::user("hi")], options);
        client().prepare(&request).unwrap().to_bytes().unwrap()
    });
    assert_eq!(one, two);
}

#[test]
fn a_request_does_not_change_the_schema_of_a_tool() {
    let shared = tool("one");
    let before = Arc::clone(&shared.spec().parameters);
    let options = with_tools(vec![shared.clone()]);
    let request = ChatRequest::new(vec![Message::user("hi")], options);
    let sent = client().prepare(&request).unwrap().to_json().unwrap();
    assert_eq!(
        sent["tools"][0]["parameters"]["additionalProperties"],
        false
    );
    assert_eq!(shared.spec().parameters, before);
    assert!(before.get("additionalProperties").is_none());
}

/// Changed facts about a tool are seen, also when the schema is the same.
#[test]
fn a_changed_tool_is_written_again() {
    let client = client();
    let sent = |tool: Tool| {
        let options = with_tools(vec![tool]);
        let request = ChatRequest::new(vec![Message::user("hi")], options);
        let body = client.prepare(&request).unwrap().to_json().unwrap();
        body["tools"][0].clone()
    };
    let old = tool("one");
    assert_eq!(sent(old.clone())["description"], "Finds it.");
    let new = old.clone().change(|spec| spec.description = "New.".into());
    assert_eq!(sent(new)["description"], "New.");
    let other = old.change(|spec| spec.parameters = Arc::new(json!({"type": "object"})));
    assert!(sent(other)["parameters"].get("required").is_none());
}

#[test]
fn a_service_tool_of_the_caller_stays_as_it_is() {
    let json: JsonMap = crate::requests::map(json!({"type": "web_search", "z": 1, "a": [2]}));
    let options: ChatOptions = with_tools(vec![Tool::service(json.clone())]);
    let request = ChatRequest::new(vec![Message::user("hi")], options);
    let sent = client().prepare(&request).unwrap().to_json().unwrap();
    assert_eq!(sent["tools"], json!([json]));
}

/// Only a part that goes in can have the mark, and an own mark of the program stays.
#[test]
fn the_end_of_the_cached_part_is_marked() {
    let input = |message: Message, cache_point| {
        let mut entry = Entry::new(message, Origin::Input);
        entry.marks.cache_point = cache_point;
        let request = ChatRequest::new(entries([entry]), ChatOptions::default());
        list(&body(&request)["input"]).remove(0)
    };
    let mark = json!({"mode": "explicit"});
    let two = || user(vec![Content::text("one"), Content::text("two")]);
    let sent = input(two(), true);
    assert!(sent["content"][0].get("prompt_cache_breakpoint").is_none());
    assert_eq!(sent["content"][1]["prompt_cache_breakpoint"], mark);
    let own = Content::text("a").with_property("prompt_cache_breakpoint", json!({"mode": "own"}));
    let own = input(user(vec![own]), true);
    assert_eq!(own["content"][0]["prompt_cache_breakpoint"]["mode"], "own");
    for message in [
        Message::assistant("answer"),
        Message::tool(vec![Content::function_result("call_1", "here")]),
    ] {
        assert_eq!(input(message.clone(), true), input(message, false));
    }
}
