//! What options become in the body of a request.

use agent_framework_core::types::{ErrorKind, JsonMap, UsageDetails};
use agent_framework_core::{ChatOptions, Instructions, ResponseFormat};
use serde_json::{Value, json};

use crate::service::{BOTH, exchange};

fn map(value: Value) -> JsonMap {
    match value {
        Value::Object(map) => map,
        _ => panic!("an object"),
    }
}

fn with_format(format: Value) -> ChatOptions {
    ChatOptions {
        response_format: Some(ResponseFormat::Other(map(format))),
        ..ChatOptions::default()
    }
}

#[test]
fn test_foundry_local_generation_options_and_usage() {
    let options = ChatOptions {
        temperature: Some(0.0),
        top_p: Some(0.8),
        max_tokens: Some(32),
        seed: Some(0),
        frequency_penalty: Some(0.0),
        presence_penalty: Some(0.0),
        stop: Some(vec!["END".to_owned()]),
        logit_bias: [("42".to_owned(), -1.0)].into_iter().collect(),
        instructions: Some(Instructions::Text("Be concise.".to_owned())),
        metadata: map(json!({"top_k": "16", "native_custom": "keep"})),
        extra: map(json!({
            "top_k": 0,
            "extra_body": {"metadata": {"top_k": "8"}, "custom_setting": "test"},
            "extra_headers": {"X-Test-Header": "present"},
        })),
        ..ChatOptions::default()
    };
    for is_streamed in BOTH {
        let (answer, bodies) = exchange(&options, is_streamed);
        let answer = answer.unwrap();
        assert_eq!(answer.text(), "Hello");
        let usage = answer.usage_details.unwrap();
        assert_eq!(usage.get(UsageDetails::INPUT), Some(5));
        assert_eq!(usage.get(UsageDetails::OUTPUT), Some(3));
        let mut expected = json!({
            "model": "test-model-id",
            "temperature": 0.0,
            "top_p": 0.8,
            "max_tokens": 32,
            "seed": 0,
            "frequency_penalty": 0.0,
            "presence_penalty": 0.0,
            "stop": ["END"],
            "logit_bias": {"42": -1},
            "metadata": {"top_k": "0", "native_custom": "keep"},
            "custom_setting": "test",
            "stream": is_streamed,
            "messages": [
                {"role": "system", "content": "Be concise."},
                {"role": "user", "content": "Hi"},
            ],
        });
        if is_streamed {
            expected["stream_options"] = json!({"include_usage": true});
        }
        assert_eq!(bodies, [expected]);
    }
}

#[test]
fn test_foundry_local_decoder_metadata_passthrough() {
    let options = ChatOptions {
        metadata: map(json!({"random_seed": "0"})),
        extra: map(json!({"extra_body": {"metadata": {"top_k": "8"}}})),
        ..ChatOptions::default()
    };
    for is_streamed in BOTH {
        let (answer, bodies) = exchange(&options, is_streamed);
        answer.unwrap();
        let expected = json!({"top_k": "8", "random_seed": "0"});
        assert_eq!(bodies[0]["metadata"], expected);
    }
}

#[test]
fn test_foundry_local_rejects_unsupported_decoder_controls() {
    for control in ["do_sample", "early_stopping"] {
        for value in [json!(false), json!(true), json!("true")] {
            let controls = map(json!({control: value}));
            let extra = |extra: Value| ChatOptions {
                extra: map(extra),
                ..ChatOptions::default()
            };
            let metadata = ChatOptions {
                metadata: controls.clone(),
                ..ChatOptions::default()
            };
            for options in [
                extra(controls.clone().into()),
                metadata,
                extra(json!({"metadata": controls})),
                extra(json!({"extra_body": controls})),
                extra(json!({"extra_body": {"metadata": controls}})),
            ] {
                for is_streamed in BOTH {
                    let (answer, bodies) = exchange(&options, is_streamed);
                    let error = answer.unwrap_err();
                    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
                    let text = format!("{control} is not supported");
                    assert!(error.message().contains(&text));
                    assert_eq!(bodies.len(), 0);
                }
            }
        }
    }
}

/// `ChatOptions::metadata` is always a map. The two open places can still have another value.
#[test]
fn test_foundry_local_invalid_decoder_metadata() {
    for wrong in [json!(0), json!("invalid"), json!(["top_k", "8"])] {
        for extra in [
            json!({"top_k": 1, "metadata": wrong}),
            json!({"top_k": 1, "extra_body": {"metadata": wrong}}),
        ] {
            let options = ChatOptions {
                extra: map(extra),
                ..ChatOptions::default()
            };
            let (answer, bodies) = exchange(&options, false);
            let error = answer.unwrap_err();
            assert!(error.message().contains("metadata must be a mapping"));
            assert_eq!(bodies.len(), 0);
        }
    }
}

fn schemas() -> [Value; 3] {
    let answer = json!({"answer": {"type": "integer"}});
    [
        json!({"type": "object", "properties": answer}),
        json!({"properties": answer}),
        json!({"$defs": {"Answer": {"type": "integer"}}, "$ref": "#/$defs/Answer"}),
    ]
}

/// A bare schema can still come from `extra_body`, which no other code looks at.
#[test]
fn test_foundry_local_raw_schema_from_older_openai_adapter() {
    for schema in schemas() {
        let options = ChatOptions {
            extra: map(json!({"extra_body": {"response_format": schema}})),
            ..ChatOptions::default()
        };
        let (answer, bodies) = exchange(&options, false);
        answer.unwrap();
        let expected = json!({"type": "json_schema", "json_schema": schema});
        assert_eq!(bodies[0]["response_format"], expected);
    }
}

#[derive(Debug, PartialEq, serde::Deserialize, schemars::JsonSchema)]
struct Answer {
    answer: i64,
}

#[test]
fn test_foundry_local_structured_responses() {
    use crate::service::{FakeService, lazy, run, send, text};
    let [schema, no_type, by_reference] = schemas();
    let typed = ChatOptions {
        response_format: Some(ResponseFormat::of::<Answer>()),
        ..ChatOptions::default()
    };
    let native = json!({"type": "json_schema", "json_schema": schema});
    let named = json!({"name": "Answer", "schema": schema, "strict": true});
    let named = json!({"type": "json_schema", "json_schema": named});
    let cases = [
        (typed, None),
        (with_format(schema.clone()), Some("/properties/answer")),
        (with_format(no_type), Some("/properties/answer")),
        (with_format(by_reference), Some("/$defs/Answer")),
        (with_format(native), Some("/properties/answer")),
        (with_format(named), Some("/properties/answer")),
    ];
    for is_streamed in BOTH {
        let ask = |options: ChatOptions| {
            let reply = text("{\"answer\": 4}", is_streamed);
            let server = agent_framework_testkit::FakeTransport::new().reply(reply);
            let answer = run(async {
                let client = lazy(&FakeService::running(), &server).await;
                send(&client, options, is_streamed).await.unwrap()
            });
            let answer: Answer = answer.parse().unwrap().unwrap();
            assert_eq!(answer, Answer { answer: 4 });
            server.bodies()[0]["response_format"].clone()
        };
        for (options, place) in cases.clone() {
            let format = ask(options);
            assert_eq!(format["type"], "json_schema");
            let schema = &format["json_schema"];
            assert!(schema.get("schema").is_none() && schema.get("name").is_none());
            let place = place.unwrap_or("/properties/answer");
            assert_eq!(schema.pointer(place).unwrap()["type"], "integer");
        }
        let any = json!({"type": "json_object"});
        assert_eq!(ask(with_format(any.clone())), any);
    }
}
