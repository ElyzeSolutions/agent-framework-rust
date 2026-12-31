//! The requests and answers have the form of recorded calls to the service of `OpenAI`.

use agent_framework_core::types::{Content, Error, ErrorKind};
use agent_framework_core::{ResponseFormat, ToolChoice};
use agent_framework_testkit::{Act, ScriptedAgent, text_updates};
use serde_json::{Value, json};

use crate::chat::{PATH, chat, read_chunks, reasons, said};
use crate::open_ai_responses_conformance_tests::speaker;

const POEM: &str = "In circuits bright, minds take flight.";

fn poem_request() -> Value {
    json!({
        "model": "gpt-4o-mini",
        "messages": [{"role": "user", "content": "Write a short poem about AI."}],
        "max_completion_tokens": 150,
        "temperature": 1.0,
        "stream": true,
    })
}

fn weather_tool() -> Value {
    json!({"type": "function", "function": {
        "name": "get_weather",
        "description": "Get the current weather in a given location",
        "parameters": {
            "type": "object",
            "properties": {
                "location": {"type": "string", "description": "The city and state, e.g. San Francisco, CA"},
                "unit": {"type": "string", "enum": ["celsius", "fahrenheit"]},
            },
            "required": ["location"],
        },
    }})
}

fn weather_call(id: &str) -> Content {
    Content::function_call(
        id,
        "get_weather",
        r#"{"location":"San Francisco, CA","unit":"fahrenheit"}"#,
    )
}

#[tokio::test]
async fn basic_request_response_async() {
    let text = "Hello! I'm doing well, thank you. How about you?";
    let agent = speaker(vec![Content::text(text)]);
    let body = json!({
        "model": "gpt-4o-mini",
        "messages": [{"role": "user", "content": "Hello, how are you?"}],
        "max_completion_tokens": 100,
        "temperature": 1.0,
        "top_p": 1.0,
    });
    let mut answer = chat(agent.clone()).complete(&body).await;
    assert!(answer["id"].as_str().unwrap().starts_with("chatcmpl-"));
    assert!(answer["created"].as_i64().unwrap() > 0);
    let (id, created) = (answer["id"].take(), answer["created"].take());
    assert!(id.is_string() && created.is_i64());
    let expected = json!({
        "id": null,
        "object": "chat.completion",
        "created": null,
        "model": "gpt-4o-mini",
        "choices": [{
            "index": 0,
            "message": {"role": "assistant", "content": text, "refusal": null},
            "logprobs": null,
            "finish_reason": "stop",
        }],
        "usage": {
            "prompt_tokens": 13,
            "completion_tokens": 30,
            "total_tokens": 43,
            "prompt_tokens_details": {"cached_tokens": 0, "audio_tokens": 0},
            "completion_tokens_details": {
                "reasoning_tokens": 0,
                "audio_tokens": 0,
                "accepted_prediction_tokens": 0,
                "rejected_prediction_tokens": 0,
            },
        },
        "service_tier": "default",
    });
    assert_eq!(answer, expected);
    let options = &agent.requests()[0].options;
    assert_eq!(options.max_tokens, Some(100));
    assert_eq!((options.temperature, options.top_p), (Some(1.0), Some(1.0)));
}

#[tokio::test]
async fn streaming_request_response_async() {
    let chunks = chat(speaker(vec![Content::text(POEM)]))
        .chunks(&poem_request())
        .await;
    for chunk in &chunks {
        assert_eq!(chunk["object"], "chat.completion.chunk");
        assert_eq!(chunk["id"], chunks[0]["id"]);
        assert_eq!(chunk["created"], chunks[0]["created"]);
        assert_eq!(chunk["model"], "gpt-4o-mini");
        assert_eq!(chunk["choices"][0]["index"], 0);
    }
    assert_eq!(chunks[0]["choices"][0]["delta"]["role"], "assistant");
    assert_eq!(said(&chunks), POEM);
    assert_eq!(reasons(&chunks[chunks.len() - 1..]), ["stop"]);
}

#[tokio::test]
async fn streaming_response_ends_with_done_sentinel_async() {
    let site = chat(speaker(vec![Content::text(POEM)]));
    let answer = site.post(PATH, &poem_request()).await;
    assert!(answer.text.ends_with("data: [DONE]\n\n"));
    assert_eq!(answer.text.matches("[DONE]").count(), 1);
    assert!(answer.chunks().len() > 1);
}

#[tokio::test]
async fn function_calling_request_response_async() {
    let agent = speaker(vec![weather_call("call_abc123xyz")]);
    let body = json!({
        "model": "gpt-4o-mini",
        "messages": [{"role": "user", "content": "What's the weather in San Francisco?"}],
        "tools": [weather_tool()],
        "tool_choice": "auto",
    });
    let answer = chat(agent.clone()).complete(&body).await;
    let choice = &answer["choices"][0];
    assert_eq!(choice["finish_reason"], "tool_calls");
    assert_eq!(choice["message"]["content"], Value::Null);
    let call = &choice["message"]["tool_calls"][0];
    assert_eq!(
        (&call["id"], &call["type"]),
        (&json!("call_abc123xyz"), &json!("function"))
    );
    let arguments: Value =
        serde_json::from_str(call["function"]["arguments"].as_str().unwrap()).unwrap();
    assert_eq!(arguments["location"], "San Francisco, CA");
    let options = &agent.requests()[0].options;
    assert_eq!(options.tool_choice, Some(ToolChoice::AUTO));
    let tool = options.tools[0].spec();
    assert_eq!(tool.name, "get_weather");
    assert_eq!(*tool.parameters, weather_tool()["function"]["parameters"]);
}

#[tokio::test]
async fn system_message_request_response_async() {
    let text =
        "Ahoy, matey! The ocean be a vast, mysterious realm full of treasures and creatures!";
    let agent = speaker(vec![Content::text(text)]);
    let body = json!({"model": "gpt-4o-mini", "max_completion_tokens": 100, "messages": [
        {"role": "system", "content": "You are a helpful assistant that speaks like a pirate."},
        {"role": "user", "content": "Tell me about the ocean."},
    ]});
    let answer = chat(agent.clone()).complete(&body).await;
    assert_eq!(answer["choices"][0]["message"]["content"], text);
    let input = &agent.requests()[0].input;
    assert_eq!(input[0].role.as_str(), "system");
    assert!(input[0].text().contains("pirate"));
}

#[tokio::test]
async fn multi_turn_conversation_request_response_async() {
    let agent = speaker(vec![Content::text("3+3 equals 6.")]);
    let body = json!({"model": "gpt-4o-mini", "max_completion_tokens": 50, "messages": [
        {"role": "user", "content": "What is 2+2?"},
        {"role": "assistant", "content": "2+2 equals 4."},
        {"role": "user", "content": "What about 3+3?"},
    ]});
    let answer = chat(agent.clone()).complete(&body).await;
    assert_eq!(answer["choices"][0]["message"]["content"], "3+3 equals 6.");
    let input = &agent.requests()[0].input;
    let roles: Vec<_> = input.iter().map(|message| message.role.as_str()).collect();
    assert_eq!(roles, ["user", "assistant", "user"]);
}

#[tokio::test]
async fn json_mode_request_response_async() {
    let text = r#"{"name":"John Doe","age":30,"occupation":"software engineer"}"#;
    let agent = speaker(vec![Content::text(text)]);
    let schema = json!({
        "type": "object",
        "properties": {
            "name": {"type": "string"},
            "age": {"type": "number"},
            "occupation": {"type": "string"},
        },
        "required": ["name", "age", "occupation"],
        "additionalProperties": false,
    });
    let body = json!({
        "model": "gpt-4o-mini",
        "messages": [
            {"role": "system", "content": "You are a helpful assistant that outputs JSON."},
            {"role": "user", "content": "Provide information about a person named John Doe."},
        ],
        "response_format": {"type": "json_schema", "json_schema": {
            "name": "person_info", "strict": true, "schema": schema,
        }},
    });
    let answer = chat(agent.clone()).complete(&body).await;
    let said = answer["choices"][0]["message"]["content"].as_str().unwrap();
    let person: Value = serde_json::from_str(said).unwrap();
    assert_eq!(person["age"], 30);
    let request = agent.requests().remove(0);
    let Some(ResponseFormat::JsonSchema(format)) = &request.options.response_format else {
        panic!("{:?}", request.options.response_format);
    };
    assert_eq!((format.name.as_str(), format.strict), ("person_info", true));
    assert_eq!(*format.schema, schema);
}

#[tokio::test]
async fn tools_serialization_deserialization_async() {
    let agent = speaker(vec![weather_call("call_abc123")]);
    let time = json!({"type": "function", "function": {
        "name": "get_time",
        "description": "Get the current time in a given timezone",
        "parameters": {"type": "object", "properties": {"timezone": {"type": "string"}}},
    }});
    let body = json!({
        "model": "gpt-4o-mini",
        "messages": [{"role": "user", "content": "What's the weather like in San Francisco?"}],
        "max_completion_tokens": 256,
        "temperature": 0.7,
        "top_p": 1,
        "tools": [weather_tool(), time],
    });
    let answer = chat(agent.clone()).complete(&body).await;
    let message = &answer["choices"][0]["message"];
    let call = &message["tool_calls"][0];
    assert_eq!(call["id"], "call_abc123");
    assert_eq!(message["content"], Value::Null);
    assert_eq!(answer["usage"]["total_tokens"], 43);
    let request = agent.requests().remove(0);
    let names = request.options.tools.iter().map(|tool| tool.name());
    assert_eq!(names.collect::<Vec<_>>(), ["get_weather", "get_time"]);
}

#[tokio::test]
async fn streaming_response_omits_done_sentinel_when_agent_stream_fails_async() {
    let error = Error::new(ErrorKind::Agent, "secret reason");
    let agent = ScriptedAgent::new(Act::Break(
        text_updates("m", &["chunk0 ", "chunk1 "]),
        error,
    ));
    let answer = chat(agent).post(PATH, &poem_request()).await;
    assert!(!answer.text.contains("[DONE]") && !answer.text.contains("secret"));
    let events = read_chunks(&answer.text);
    assert_eq!(said(&events), "chunk0 chunk1 ");
    assert_eq!(events.last().unwrap()["error"]["type"], "server_error");
    assert_eq!(reasons(&events), [""; 0]);
}
