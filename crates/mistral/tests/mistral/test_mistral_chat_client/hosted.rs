//! An agent behind a server that takes requests of the Responses API. The options come from the caller.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::ErrorKind;
use agent_framework_core::{Agent as _, Delivery, RunRequest};
use agent_framework_hosting_openai::AllowedOptions;
use agent_framework_hosting_openai::responses::{ResponsesRun, responses_to_run};
use http::header::AUTHORIZATION;
use serde_json::{Value, json};

use crate::service::{Server, builder, client_of, event, run, say, stream_answer, whole_answer};

const BOTH: [Delivery; 2] = [Delivery::Whole, Delivery::Streamed];

/// The run for a request of a caller who may set everything.
fn requested(delivery: Delivery, fields: Value) -> ResponsesRun {
    let mut body = json!({"input": "hi", "stream": delivery == Delivery::Streamed});
    let fields = fields.as_object().unwrap().clone();
    body.as_object_mut().unwrap().extend(fields);
    let run = responses_to_run(body.as_object().unwrap(), &AllowedOptions::all()).unwrap();
    assert_eq!(run.stream, delivery == Delivery::Streamed);
    run
}

#[test]
fn test_responses_agent_rejects_per_call_transport_arguments() {
    for delivery in BOTH {
        for (name, value) in [
            ("server_url", json!("https://override.example")),
            ("http_headers", json!({"X-Test-Override": "value"})),
            ("retries", json!({})),
            ("timeout_ms", json!(1000)),
        ] {
            let asked = requested(delivery, json!({name: value}));
            assert_eq!(asked.options.extra[name], value);
            let server = Server::default();
            let agent = ChatAgent::builder(client_of(&server)).build().unwrap();
            let request = RunRequest {
                delivery,
                ..asked.into()
            };
            let error = run(agent.respond(request).finish()).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidValue);
            let expected = format!("cannot be supplied per call: {name}");
            assert!(error.message().contains(&expected), "{error}");
            assert_eq!(server.requests().len(), 0);
        }
    }
}

#[test]
fn test_responses_agent_preserves_normal_options_and_configured_endpoint() {
    let url = "https://configured.example";
    for delivery in BOTH {
        for with_nulls in [false, true] {
            let mut fields =
                json!({"max_output_tokens": 32, "temperature": 0.5, "safe_prompt": true});
            if with_nulls {
                for name in ["http_headers", "retries", "server_url", "timeout_ms"] {
                    fields[name] = Value::Null;
                }
            }
            let asked = requested(delivery, fields);
            assert_eq!(asked.options.max_tokens, Some(32));
            assert_eq!(asked.options.temperature, Some(0.5));
            assert_eq!(json!(asked.options.extra), json!({"safe_prompt": true}));

            let server = Server::new([match delivery {
                Delivery::Whole => whole_answer(say("ok")),
                Delivery::Streamed => {
                    stream_answer([event(json!({"content": "ok"}), Some("stop"))])
                }
            }]);
            let connected = server.clone();
            let client = builder().api_key("test-key").server_url(url);
            let client = client.connect_with(move |address| {
                assert_eq!(address, url);
                Ok(connected)
            });
            let agent = ChatAgent::builder(client.build().unwrap()).instructions("Be brief.");
            let agent = agent.build().unwrap();
            let request = RunRequest {
                delivery,
                ..asked.into()
            };
            let answer = run(agent.respond(request).finish()).unwrap();
            assert_eq!(answer.text(), "ok");
            let request = server.request();
            assert_eq!(request.path, "v1/chat/completions");
            assert_eq!(request.headers[AUTHORIZATION], "Bearer test-key");
            let expected = json!({
                "model": "mistral-small-latest",
                "stream": delivery == Delivery::Streamed,
                "messages": [
                    {"role": "system", "content": "Be brief."},
                    {"role": "user", "content": "hi"},
                ],
                "max_tokens": 32,
                "temperature": 0.5,
                "safe_prompt": true,
                // Each agent asks for this one, also in Python.
                "tool_choice": "auto",
            });
            assert_eq!(server.bodies(), [expected]);
        }
    }
}
