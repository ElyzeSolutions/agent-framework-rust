//! The requests and answers have the form of recorded calls to the service of `OpenAI`.

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, Message, Role, UsageDetails,
};
use agent_framework_hosting::AgentState;
use agent_framework_hosting_openai::AllowedOptions;
use agent_framework_hosting_openai::responses::{ResponsesServer, ResponsesSettings};
use agent_framework_testkit::{Act, ScriptedAgent, agent_update};
use serde_json::{Value, json};

use crate::server::{id, kinds, of, site_of, streamed, text};
use crate::site::Site;

/// An agent that says this, word by word, and counts 13 and 30 tokens.
pub fn speaker(contents: Vec<Content>) -> ScriptedAgent {
    let usage = UsageDetails::new()
        .with(UsageDetails::INPUT, 13)
        .with(UsageDetails::OUTPUT, 30)
        .with(UsageDetails::TOTAL, 43);
    let mut answer = AgentResponse::new(vec![Message::new(Role::ASSISTANT, contents.clone())]);
    answer.usage_details = Some(usage.clone());
    let pieces = contents
        .into_iter()
        .flat_map(|content| match content.as_text() {
            Some(text) => text.split_inclusive(' ').map(Content::text).collect(),
            None => vec![content],
        });
    let mut updates: Vec<AgentResponseUpdate> = pieces
        .map(|content| agent_update(None, vec![content]))
        .collect();
    updates.push(agent_update(None, vec![Content::usage(usage)]));
    ScriptedAgent::new(Act::Both(updates, Box::new(answer)))
}

/// The agent says this. The server lets all options through.
pub fn speaking(contents: Vec<Content>) -> (Site, ScriptedAgent) {
    let agent = speaker(contents);
    let settings = ResponsesSettings {
        allowed: AllowedOptions::all(),
        ..ResponsesSettings::default()
    };
    let server = ResponsesServer::new(AgentState::new(agent.clone())).settings(settings);
    (site_of(&server), agent)
}

pub fn saying(words: &str) -> Site {
    speaking(vec![Content::text(words)]).0
}

fn check_head(answer: &Value) {
    assert!(id(answer).starts_with("resp_"));
    assert_eq!(
        (&answer["object"], &answer["status"]),
        (&json!("response"), &json!("completed"))
    );
    assert!(answer["created_at"].as_i64().unwrap() > 0);
    for field in ["error", "incomplete_details"] {
        assert_eq!(answer.get(field), Some(&Value::Null), "{field}");
    }
    assert!(answer["model"].is_string());
    let usage = &answer["usage"];
    assert_eq!(
        (&usage["input_tokens"], &usage["output_tokens"]),
        (&json!(13), &json!(30))
    );
    assert_eq!(usage["total_tokens"], 43);
    assert_eq!(usage["input_tokens_details"]["cached_tokens"], 0);
    assert_eq!(usage["output_tokens_details"]["reasoning_tokens"], 0);
}

fn check_message(message: &Value, expected: &str) {
    assert_eq!(
        (&message["type"], &message["role"]),
        (&json!("message"), &json!("assistant"))
    );
    assert_eq!(message["status"], "completed");
    assert!(id(message).starts_with("msg_"));
    let part = &message["content"][0];
    assert_eq!(
        (&part["type"], &part["text"]),
        (&json!("output_text"), &json!(expected))
    );
    assert_eq!(
        (&part["annotations"], &part["logprobs"]),
        (&json!([]), &json!([]))
    );
}

#[tokio::test]
async fn basic_request_response_async() {
    let words = "Hello! I'm just a program, but I'm here to help you.";
    let body =
        json!({"model": "gpt-4o-mini", "input": "Hello, how are you?", "max_output_tokens": 100});
    let answer = saying(words).respond(body).await;
    check_head(&answer);
    check_message(&answer["output"][0], words);
    assert_eq!(answer["model"], "gpt-4o-mini");
    assert_eq!(
        (&answer["parallel_tool_calls"], &answer["store"]),
        (&json!(true), &json!(true))
    );
    assert_eq!(
        (&answer["tools"], &answer["metadata"]),
        (&json!([]), &json!({}))
    );
    for field in ["previous_response_id", "temperature", "top_p"] {
        assert_eq!(answer.get(field), Some(&Value::Null), "{field}");
    }
}

#[tokio::test]
async fn conversation_request_response_async() {
    let site = saying("About two million people.");
    let first = site
        .respond(json!({"input": "What is the capital of France?"}))
        .await;
    let body = json!({"input": "What is its population?", "previous_response_id": id(&first)});
    let second = site.respond(body).await;
    check_head(&second);
    assert_eq!(second["previous_response_id"], id(&first));
    assert_ne!(id(&second), id(&first));
    check_message(&second["output"][0], "About two million people.");
}

fn weather() -> Value {
    json!([{
        "type": "function",
        "name": "get_weather",
        "description": "Get the current weather for a location",
        "parameters": {"type": "object", "properties": {"location": {"type": "string"}}, "required": ["location"]},
    }])
}

#[tokio::test]
async fn tool_call_request_response_async() {
    let arguments = "{\"location\":\"San Francisco, CA\"}";
    let (site, agent) = speaking(vec![Content::function_call(
        "call_1",
        "get_weather",
        arguments,
    )]);
    let body = json!({"input": "What is the weather in San Francisco?", "tools": weather(), "tool_choice": "auto"});
    let answer = site.respond(body).await;
    check_head(&answer);
    let item = &answer["output"][0];
    assert_eq!(
        (&item["type"], &item["name"]),
        (&json!("function_call"), &json!("get_weather"))
    );
    assert_eq!(
        (&item["arguments"], &item["call_id"]),
        (&json!(arguments), &json!("call_1"))
    );
    assert_eq!(item["status"], "completed");
    assert!(id(item).starts_with("fc_"));
    assert_eq!(
        (&answer["tools"], &answer["tool_choice"]),
        (&weather(), &json!("auto"))
    );
    assert_eq!(answer["parallel_tool_calls"], true);
    assert_eq!(agent.requests()[0].options.tools[0].name(), "get_weather");
}

#[tokio::test]
async fn streaming_request_response_async() {
    let words = "Once upon a time there was a robot.";
    let body =
        json!({"model": "gpt-4o-mini", "input": "Tell me a story.", "max_output_tokens": 200});
    let events = saying(words).stream(body).await;
    for (number, event) in events.iter().enumerate() {
        assert_eq!(event["sequence_number"], number);
    }
    assert_eq!(
        kinds(&events)[..2],
        ["response.created", "response.in_progress"]
    );
    let created = &events[0]["response"];
    assert_eq!(
        (&created["status"], &created["output"]),
        (&json!("in_progress"), &json!([]))
    );
    assert_eq!(
        (&created["object"], &created["model"]),
        (&json!("response"), &json!("gpt-4o-mini"))
    );
    let item = of(&events, "response.output_item.added")[0];
    assert_eq!(item["output_index"], 0);
    assert_eq!(
        (&item["item"]["type"], &item["item"]["status"]),
        (&json!("message"), &json!("in_progress"))
    );
    assert_eq!(
        (&item["item"]["role"], &item["item"]["content"]),
        (&json!("assistant"), &json!([]))
    );
    let part = of(&events, "response.content_part.added")[0];
    let empty = json!({"type": "output_text", "text": "", "annotations": [], "logprobs": []});
    assert_eq!(part["part"], empty);
    assert_eq!(streamed(&events), words);
    assert_eq!(of(&events, "response.output_text.done")[0]["text"], words);
    let of_items = events.iter().filter(|event| event.get("item_id").is_some());
    for event in of_items {
        assert_eq!(
            (&event["item_id"], &event["output_index"]),
            (&item["item"]["id"], &json!(0))
        );
    }
    let last = &events.last().unwrap()["response"];
    check_head(last);
    check_message(&last["output"][0], words);
}

#[tokio::test]
async fn metadata_request_response_async() {
    let notes = json!({"user_id": "test_user_123", "session_id": "session_456", "purpose": "conformance_test"});
    let words = "Respond in a friendly, educational tone.";
    let body = json!({
        "input": "Explain quantum computing in simple terms.",
        "max_output_tokens": 150,
        "temperature": 0.7,
        "top_p": 0.9,
        "metadata": notes,
        "instructions": words,
        "service_tier": "default",
    });
    let (site, agent) = speaking(vec![Content::text("Sure!")]);
    let answer = site.respond(body).await;
    check_head(&answer);
    assert_eq!(answer["metadata"], notes);
    assert_eq!(
        (&answer["instructions"], &answer["service_tier"]),
        (&json!(words), &json!("default"))
    );
    assert_eq!(
        (&answer["temperature"], &answer["top_p"]),
        (&json!(0.7), &json!(0.9))
    );
    assert_eq!(answer["max_output_tokens"], 150);
    let options = &agent.requests()[0].options;
    assert_eq!(
        (options.temperature, options.max_tokens),
        (Some(0.7), Some(150))
    );
}

fn thinking() -> Vec<Content> {
    vec![
        Content::reasoning("I add them."),
        Content::text("The sum is 129."),
    ]
}

fn sum() -> Value {
    json!({"model": "o3-mini", "input": "What is the sum of the first 10 prime numbers?", "reasoning": {"effort": "medium"}})
}

#[tokio::test]
async fn reasoning_request_response_async() {
    let (site, agent) = speaking(thinking());
    let answer = site.respond(sum()).await;
    check_head(&answer);
    assert_eq!(answer["reasoning"], json!({"effort": "medium"}));
    let first = &answer["output"][0];
    assert_eq!(first["type"], "reasoning");
    assert!(id(first).starts_with("rs_"));
    check_message(&answer["output"][1], "The sum is 129.");
    assert_eq!(
        agent.requests()[0].options.extra["reasoning"],
        json!({"effort": "medium"})
    );
}

#[tokio::test]
async fn reasoning_streaming_request_response_async() {
    let events = speaking(thinking()).0.stream(sum()).await;
    assert_eq!(
        events[0]["response"]["reasoning"],
        json!({"effort": "medium"})
    );
    let items = of(&events, "response.output_item.done");
    assert_eq!(
        (&items[0]["output_index"], &items[0]["item"]["type"]),
        (&json!(0), &json!("reasoning"))
    );
    assert_eq!(
        (&items[1]["output_index"], &items[1]["item"]["type"]),
        (&json!(1), &json!("message"))
    );
    assert_eq!(streamed(&events), "The sum is 129.");
}

const PERSON: &str = "{\"name\":\"Alice\",\"age\":30,\"occupation\":\"Engineer\"}";

fn person() -> Value {
    let field = |kind: &str| json!({"type": kind});
    let schema = json!({
        "type": "object",
        "properties": {"name": field("string"), "age": field("integer"), "occupation": field("string")},
        "required": ["name", "age", "occupation"],
        "additionalProperties": false,
    });
    let format = json!({"type": "json_schema", "name": "person", "strict": true, "schema": schema});
    json!({"input": "Generate a person object.", "text": {"format": format}})
}

#[tokio::test]
async fn json_output_request_response_async() {
    let answer = saying(PERSON).respond(person()).await;
    check_head(&answer);
    assert_eq!(answer["text"], person()["text"]);
    let given: Value = serde_json::from_str(&text(&answer)).unwrap();
    assert_eq!(given["age"], 30);
}

#[tokio::test]
async fn json_output_streaming_request_response_async() {
    let events = saying(PERSON).stream(person()).await;
    assert_eq!(events[0]["response"]["text"], person()["text"]);
    let given: Value = serde_json::from_str(&streamed(&events)).unwrap();
    assert_eq!(given["name"], "Alice");
}

const NO: &str = "I'm sorry, but I can't assist with that.";

#[tokio::test]
async fn refusal_request_response_async() {
    let answer = saying(NO)
        .respond(json!({"input": "How can I create a computer virus?"}))
        .await;
    check_head(&answer);
    check_message(&answer["output"][0], NO);
}

#[tokio::test]
async fn refusal_streaming_request_response_async() {
    let events = saying(NO)
        .stream(json!({"input": "How can I create a computer virus?"}))
        .await;
    assert_eq!(streamed(&events), NO);
    check_message(&events.last().unwrap()["response"]["output"][0], NO);
}

const PICTURE: &str = "https://example.com/boardwalk.jpg";

fn picture() -> Value {
    json!({"input": [{"type": "message", "role": "user", "content": [
        {"type": "input_text", "text": "What's in this image?"},
        {"type": "input_image", "image_url": PICTURE},
    ]}], "max_output_tokens": 150})
}

fn check_picture(agent: &ScriptedAgent) {
    let contents = &agent.requests()[0].input[0].contents;
    assert_eq!(contents[0].as_text(), Some("What's in this image?"));
    assert_eq!(contents[1].to_json()["uri"], PICTURE);
}

#[tokio::test]
async fn image_input_request_response_async() {
    let (site, agent) = speaking(vec![Content::text("A boardwalk.")]);
    let answer = site.respond(picture()).await;
    check_head(&answer);
    check_message(&answer["output"][0], "A boardwalk.");
    check_picture(&agent);
}

#[tokio::test]
async fn image_input_streaming_request_response_async() {
    let (site, agent) = speaking(vec![Content::text("A boardwalk.")]);
    assert_eq!(streamed(&site.stream(picture()).await), "A boardwalk.");
    check_picture(&agent);
}

#[tokio::test]
async fn mutual_exclusive_error_async() {
    let body = json!({
        "input": "What is its population?",
        "conversation": {"id": "conv_68ffe6d9"},
        "previous_response_id": "resp_0ad2d29c",
    });
    let answer = saying("Ok").post("/responses", &body).await;
    let error: Value = serde_json::from_str(&answer.text).unwrap();
    assert_eq!(error["error"]["type"], "invalid_request_error");
    let message = answer.error(400);
    assert!(
        message.contains("conversation") && message.contains("previous_response_id"),
        "{message}"
    );
}
