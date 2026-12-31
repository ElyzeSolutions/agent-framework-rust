//! What the service gets.

use agent_framework_core::types::{Content, Message};
use agent_framework_core::{ChatOptions, ChatRequest, Tool};
use serde_json::{Value, json};

use crate::completions::{body_of, client};
use crate::requests::{assistant, map};

fn body(messages: Vec<Message>, options: ChatOptions) -> Value {
    let body = client().prepare(&ChatRequest::new(messages, options));
    body.unwrap().to_json().unwrap()
}

/// .NET writes `null` for a call without arguments, and a content as a result becomes its JSON. Here the arguments are an empty object
/// and the result is the text, because some services refuse the null.
#[test]
fn assistant_message_with_both_tools_and_content_non_streaming() {
    let call = |id, name| Content::function_call(id, name, "{}");
    let result = |id, text: &str| Content::function_result(id, vec![Content::text(text)]);
    let messages = vec![
        Message::system("You are a really nice friend."),
        Message::user("hello!"),
        assistant(vec![
            Content::text("hi, how are you?"),
            call("12345", "SayHello"),
            call("12346", "SayHi"),
        ]),
        Message::tool(vec![
            result("12345", "Said hello"),
            result("12346", "Said hi"),
        ]),
        Message::assistant("You are great."),
        Message::user("Thanks!"),
    ];
    let sent = |id, name| json!({"id": id, "type": "function", "function": {"name": name, "arguments": "{}"}});
    let calls = [sent("12345", "SayHello"), sent("12346", "SayHi")];
    assert_eq!(
        body(messages, ChatOptions::default())["messages"],
        json!([
            {"role": "system", "content": "You are a really nice friend."},
            {"role": "user", "content": "hello!"},
            {"role": "assistant", "content": "hi, how are you?", "tool_calls": calls},
            {"role": "tool", "tool_call_id": "12345", "content": "Said hello"},
            {"role": "tool", "tool_call_id": "12346", "content": "Said hi"},
            {"role": "assistant", "content": "You are great."},
            {"role": "user", "content": "Thanks!"},
        ])
    );
}

#[test]
fn multiple_messages_non_streaming() {
    let messages = vec![
        Message::system("You are a really nice friend."),
        Message::user("hello!"),
        Message::assistant("hi, how are you?"),
        Message::user("i'm good. how are you?"),
    ];
    let options = ChatOptions {
        temperature: Some(0.25),
        frequency_penalty: Some(0.75),
        presence_penalty: Some(0.5),
        stop: Some(vec!["great".into()]),
        seed: Some(42),
        ..ChatOptions::default()
    };
    assert_eq!(
        body(messages, options),
        json!({
            "messages": [
                {"role": "system", "content": "You are a really nice friend."},
                {"role": "user", "content": "hello!"},
                {"role": "assistant", "content": "hi, how are you?"},
                {"role": "user", "content": "i'm good. how are you?"},
            ],
            "model": "test-model",
            "temperature": 0.25,
            "frequency_penalty": 0.75,
            "presence_penalty": 0.5,
            "stop": ["great"],
            "seed": 42,
            "stream": true,
            "stream_options": {"include_usage": true},
        })
    );
}

#[test]
fn strongly_typed_options_all_sent() {
    let schema = json!({
        "type": "object",
        "properties": {"name": {"type": "string"}},
        "required": ["name"],
        "additionalProperties": false,
    });
    let options = ChatOptions {
        metadata: map(json!({"something": "else"})),
        user: Some("12345".into()),
        store: Some(true),
        logit_bias: [("12".to_owned(), 34.0)].into_iter().collect(),
        allow_multiple_tool_calls: Some(false),
        tools: vec![Tool::declaration("GetPersonAge", "", schema.clone())],
        extra: map(json!({"logprobs": true, "top_logprobs": 42})),
        ..ChatOptions::default()
    };
    let function = json!({"name": "GetPersonAge", "description": "", "parameters": schema});
    assert_eq!(
        body_of(options),
        json!({
            "metadata": {"something": "else"},
            "user": "12345",
            "messages": [{"role": "user", "content": "Hello"}],
            "model": "test-model",
            "top_logprobs": 42,
            "store": true,
            "logit_bias": {"12": 34},
            "logprobs": true,
            "tools": [{"type": "function", "function": function}],
            "parallel_tool_calls": false,
            "stream": true,
            "stream_options": {"include_usage": true},
        })
    );
}
