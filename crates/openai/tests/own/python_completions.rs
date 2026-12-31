//! Requests and answers of the Chat Completions API, compared with the results of the Python version.
//!
//! `python_completions.py` writes the cases and the results.

use agent_framework_core::types::{ChatResponse, Content, ContentKind, Message, Role};
use agent_framework_core::{ChatOptions, ChatRequest, ToolChoice};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::completions::{client, read, stream};
use crate::requests::{list, map, open};

#[derive(Deserialize)]
struct Cases {
    requests: Vec<Request>,
    answers: Vec<Answer>,
    streams: Vec<Stream>,
}

#[derive(Deserialize)]
struct Request {
    why: String,
    messages: Vec<Value>,
    options: Value,
    body: Option<Value>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct Answer {
    why: String,
    body: Value,
    answer: Value,
}

#[derive(Deserialize)]
struct Stream {
    why: String,
    chunks: Vec<Value>,
    answer: Value,
}

fn cases() -> Cases {
    serde_json::from_str(include_str!("python_completions.json")).unwrap()
}

/// Requests that are different here: the messages, or an object with the fields.
fn differences() -> Vec<(&'static str, Value)> {
    let call =
        json!({"id": "call_1", "type": "function", "function": {"name": "f", "arguments": "{}"}});
    let result = json!({"role": "tool", "tool_call_id": "call_1", "content": "ok"});
    let said = |role: &str, text: &str| json!({"role": role, "content": text});
    let call_of = |id: &str| {
        let mut call = call.clone();
        call["id"] = id.into();
        call
    };
    let turn = |text: &str, calls: &[Value]| json!({"role": "assistant", "content": text, "tool_calls": calls});
    vec![
        // The service refuses a call when another message of the model comes before its result.
        (
            "a conversation with a call",
            json!([
                said("system", "rules"),
                said("user", "hi"),
                turn("one\ntwo", std::slice::from_ref(&call)),
                result,
                said("user", "more"),
            ]),
        ),
        (
            "a text, a call, a text and a call",
            json!([turn("a\nb", &[call_of("1"), call_of("2")])]),
        ),
        (
            "a call, a text and a text",
            json!([turn("a\nb", std::slice::from_ref(&call))]),
        ),
        // The service refuses a null.
        (
            "a call without arguments",
            json!([{"role": "assistant", "tool_calls": [call]}]),
        ),
        // Python gives the role of the message to a result, and the service refuses it. Only a tool has results.
        (
            "a result of a person",
            json!([said("user", "a"), result, said("user", "b")]),
        ),
        (
            "a result of the model",
            json!([
                {"role": "assistant", "content": "a", "tool_calls": [call]},
                result,
                said("assistant", "b"),
            ]),
        ),
        (
            "a refusal and a result",
            json!([{"role": "assistant", "content": "a\nb", "refusal": "no"}, result]),
        ),
        // The result of a tool has no reasoning, but Python puts it there.
        (
            "details before a result",
            json!([result, {"role": "assistant", "content": "", "reasoning_details": [1]}]),
        ),
        (
            "details after a result",
            json!([{"role": "assistant", "content": "a", "reasoning_details": [1]}, result]),
        ),
        // The service refuses the strict mode for an object that is open on purpose, and nobody asked for that mode.
        (
            "a schema with other fields",
            json!({"response_format": {"type": "json_schema", "json_schema": {
                "name": "A b!",
                "schema": {"type": "object", "additionalProperties": true},
                "strict": false,
            }}}),
        ),
        // The strict mode needs this for the inner objects too.
        (
            "a schema with a description",
            json!({"response_format": {"type": "json_schema", "json_schema": {
                "name": "response",
                "schema": {
                    "description": "d",
                    "properties": {
                        "a": {"type": "object", "properties": {}, "additionalProperties": false},
                    },
                },
                "strict": true,
            }}}),
        ),
    ]
}

/// Collects what is different, so that one run shows all of it.
#[derive(Default)]
struct Wrong(Vec<String>);

impl Wrong {
    fn compare(&mut self, why: &str, own: &Value, python: &Value) {
        if readable(own) != readable(python) {
            let text = format!("{why}\n  here:   {own}\n  python: {python}");
            self.0.push(text);
        }
    }
}

/// Reads the arguments of a call, because the order of the keys in their text can be different. A property that is null is absent here.
fn readable(value: &Value) -> Value {
    match value {
        Value::String(text) if text.starts_with('{') => {
            serde_json::from_str(text).unwrap_or_else(|_| value.clone())
        }
        Value::Array(items) => items.iter().map(readable).collect(),
        Value::Object(fields) => {
            let read = |(key, value): (&String, &Value)| {
                let mut value = readable(value);
                if let Value::Object(fields) = &mut value
                    && key == "properties"
                {
                    fields.retain(|_, value| !value.is_null());
                }
                (key.clone(), value)
            };
            Value::Object(fields.iter().map(read).collect())
        }
        other => other.clone(),
    }
}

impl Drop for Wrong {
    fn drop(&mut self) {
        assert!(self.0.is_empty(), "{}", self.0.join("\n"));
    }
}

fn message(json: &Value) -> Message {
    let contents = list(&json["contents"]).into_iter();
    let contents = contents.map(|it| Content::from_json(map(it)).unwrap());
    let role = Role::from(json["role"].as_str().unwrap().to_owned());
    let mut message = Message::new(role, contents.collect());
    message.author_name = json["author_name"].as_str().map(str::to_owned);
    if let Value::Object(properties) = &json["additional_properties"] {
        message.additional_properties.clone_from(properties);
    }
    message
}

#[test]
fn makes_the_same_request_as_python() {
    let mut differences = differences();
    let mut wrong = Wrong::default();
    for case in cases().requests {
        let messages: Vec<_> = case.messages.iter().map(message).collect();
        let mut options: ChatOptions = open(case.options);
        if let Some(choice) = options.extra.remove("tool_choice") {
            options.tool_choice = ToolChoice::from_json(&choice).unwrap();
        }
        let request = ChatRequest::new(messages, options);
        let own = match client().prepare(&request) {
            Ok(body) => {
                let mut body = body.to_json().unwrap();
                // Python adds them when it sends the request.
                let fields = body.as_object_mut().unwrap();
                fields.remove("stream");
                fields.remove("stream_options");
                body
            }
            Err(error) => error.message().into(),
        };
        let mut expected = case.body.unwrap_or_else(|| case.error.unwrap().into());
        let place = differences.iter().position(|(why, _)| *why == case.why);
        if let Some(place) = place {
            match differences.remove(place).1 {
                Value::Object(fields) => expected.as_object_mut().unwrap().extend(fields),
                messages => expected["messages"] = messages,
            }
        }
        wrong.compare(&case.why, &own, &expected);
    }
    assert!(differences.is_empty(), "{differences:?}");
}

fn shown(response: &ChatResponse) -> Value {
    let content = |content: &Content| {
        let mut json = content.to_json();
        // The id of the framework is new each time.
        if matches!(content.kind, ContentKind::FunctionCall(_)) {
            json.remove("id");
        }
        Value::Object(json)
    };
    let message = |it: &Message| {
        let contents: Vec<_> = it.contents.iter().map(content).collect();
        json!({"role": it.role, "message_id": it.message_id, "contents": contents})
    };
    json!({
        "messages": response.messages.iter().map(message).collect::<Vec<_>>(),
        "response_id": response.response_id,
        "created_at": response.created_at,
        "model": response.model,
        "finish_reason": response.finish_reason,
        "usage": response.usage_details,
        "properties": response.additional_properties,
    })
}

#[test]
fn reads_the_same_answer_as_python() {
    let mut wrong = Wrong::default();
    let mut dropped_calls = 0;
    for mut case in cases().answers {
        let mut own = shown(&read(&case.body).unwrap());
        // Python drops the call, and nobody can answer it.
        if case.why == "a tool of another kind" {
            let call = json!({"id": "c2", "type": "custom", "custom": {"name": "g", "input": "x"}});
            let contents = case.answer["messages"][0]["contents"].as_array_mut();
            contents.unwrap().push(json!({
                "type": "custom",
                "additional_properties": {"openai": {"tool_call": call}},
            }));
            dropped_calls += 1;
        }
        // Python gives a message its id only in a stream.
        for message in own["messages"].as_array_mut().unwrap() {
            message["message_id"] = Value::Null;
        }
        wrong.compare(&case.why, &own, &case.answer);
    }
    assert_eq!(dropped_calls, 1);
}

#[test]
fn reads_the_same_stream_as_python() {
    let mut wrong = Wrong::default();
    for case in cases().streams {
        let own = shown(stream(&case.chunks).answer());
        wrong.compare(&case.why, &own, &case.answer);
    }
}
