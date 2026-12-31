//! `ChatOptionsTests.cs`, for the options as JSON.

use agent_framework_core::types::{ContinuationToken, JsonMap};
use agent_framework_core::{ChatOptions, Instructions, ResponseFormat, Tool, ToolChoice};
use serde_json::{Value, json};

use crate::support::map;

/// Each option that can be in JSON, with the names that Python has.
fn known_payload() -> Value {
    json!({
        "model": "modelId",
        "instructions": "Some instructions",
        "tool_choice": {"mode": "required"},
        "allow_multiple_tool_calls": false,
        "response_format": {
            "type": "json_schema",
            "json_schema": {
                "name": "answer",
                "schema": {"type": "object"},
                "strict": true,
                "description": "The answer.",
            },
        },
        "temperature": 0.1,
        "top_p": 0.3,
        "max_tokens": 2,
        "stop": ["stop1", "stop2"],
        "seed": 12345,
        "logit_bias": {"42": -1.0},
        "frequency_penalty": 0.4,
        "presence_penalty": 0.5,
        "metadata": {"team": "a"},
        "user": "user-1",
        "store": false,
        "conversation_id": "12345",
        "continuation_token": {"response_id": "r-1"},
        "extra": {"reasoning": {"effort": "high"}},
        "additional_properties": {"key": "value"},
    })
}

/// Saves the options and reads them again. `ChatOptions` holds functions, so it has no `==`: the JSON is compared.
fn comes_back(options: &ChatOptions) -> JsonMap {
    let json = options.to_json().unwrap();
    let read = ChatOptions::from_json(json.clone()).unwrap();
    assert_eq!(read.to_json().unwrap(), json);
    json
}

#[test]
fn json_deserialization_known_payload() {
    let options = ChatOptions::from_json(map(known_payload())).unwrap();
    assert_eq!(options.model.as_deref(), Some("modelId"));
    assert_eq!(options.instructions, Some("Some instructions".into()));
    assert_eq!(options.tool_choice, Some(ToolChoice::REQUIRED));
    assert_eq!(options.allow_multiple_tool_calls, Some(false));
    let Some(ResponseFormat::JsonSchema(format)) = &options.response_format else {
        panic!("{:?}", options.response_format);
    };
    assert_eq!((&*format.name, format.strict), ("answer", true));
    assert_eq!(format.description.as_deref(), Some("The answer."));
    assert_eq!(*format.schema, json!({"type": "object"}));
    assert_eq!((options.temperature, options.top_p), (Some(0.1), Some(0.3)));
    assert_eq!((options.max_tokens, options.seed), (Some(2), Some(12345)));
    assert_eq!(options.stop.unwrap(), ["stop1", "stop2"]);
    assert_eq!(options.logit_bias["42"], -1.0);
    assert_eq!(options.frequency_penalty, Some(0.4));
    assert_eq!(options.presence_penalty, Some(0.5));
    assert_eq!(options.metadata["team"], "a");
    assert_eq!(options.user.as_deref(), Some("user-1"));
    assert_eq!(options.store, Some(false));
    assert_eq!(options.conversation_id.as_deref(), Some("12345"));
    let token = ContinuationToken(map(json!({"response_id": "r-1"})));
    assert_eq!(options.continuation_token, Some(token));
    assert_eq!(options.extra["reasoning"]["effort"], "high");
    assert_eq!(options.additional_properties["key"], "value");

    // A wrong name in a file is not lost without a word.
    for wrong in [
        json!({"temprature": 1}),
        json!({"max_tokens": "2"}),
        json!({"instructions": 3}),
        json!({"tool_choice": {"mode": "always"}}),
    ] {
        ChatOptions::from_json(map(wrong)).unwrap_err();
    }
}

#[test]
fn json_serialization_roundtrips() {
    let mut options = ChatOptions::from_json(map(known_payload())).unwrap();
    options.tools = vec![Tool::declaration("t", "", json!({"type": "object"}))];
    // The code of a tool has no JSON form, so no tool is saved.
    assert_eq!(Value::Object(comes_back(&options)), known_payload());

    let service = map(json!({"type": "json_schema", "schema": {"type": "object"}}));
    for format in [
        ResponseFormat::Text,
        ResponseFormat::JsonObject,
        ResponseFormat::schema("s", json!({"type": "object"})),
        ResponseFormat::Other(service),
    ] {
        let options = ChatOptions {
            response_format: Some(format.clone()),
            ..ChatOptions::default()
        };
        let read = ChatOptions::from_json(comes_back(&options)).unwrap();
        assert_eq!(read.response_format, Some(format));
    }
    let parts = Instructions::Parts(vec![json!({"type": "text", "text": "Be short."})]);
    let options = ChatOptions {
        instructions: Some(parts.clone()),
        ..ChatOptions::default()
    };
    let read = ChatOptions::from_json(comes_back(&options)).unwrap();
    assert_eq!(read.instructions, Some(parts));
}

#[test]
fn json_serialization_roundtrips_default_options() {
    assert!(comes_back(&ChatOptions::default()).is_empty());
    let options = ChatOptions {
        model: Some("modelId".to_owned()),
        temperature: Some(0.1),
        max_tokens: Some(2),
        stop: Some(Vec::new()),
        ..ChatOptions::default()
    };
    // An empty list says that nothing ends the answer.
    let wanted = json!({"model": "modelId", "temperature": 0.1, "max_tokens": 2, "stop": []});
    assert_eq!(Value::Object(comes_back(&options)), wanted);
}
