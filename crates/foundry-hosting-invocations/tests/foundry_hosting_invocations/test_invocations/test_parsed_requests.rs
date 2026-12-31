//! How a body becomes a turn.

use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Message, Role};
use agent_framework_core::{ChatOptions, Delivery};
use agent_framework_foundry_hosting::{ExtraFields, InvalidHostedRequest, ParsedAgentRequest};
use agent_framework_testkit::{ActingAgent, Logs, tool};
use serde_json::{Value, json};

use super::{host, parse};
use crate::support::Caller;
use crate::support::sessions::Sessions;

fn agent() -> ActingAgent {
    ActingAgent::streaming(&["ok"])
}

#[tokio::test]
async fn test_parser_can_report_client_errors() {
    let host = parse(host(&agent(), &Sessions::default()), |_| {
        Err(InvalidHostedRequest::new("prompt must be a string"))
    });
    let reply = Caller::local(host).send(&json!({})).await;
    assert_eq!(reply.status, 400);
    let error =
        json!({"message": "prompt must be a string", "code": "invalid_request", "status": 400});
    assert_eq!(reply.json(), json!({"error": error}));
}

/// A tool is a value of the program. The run gets the same one.
#[tokio::test]
async fn test_parser_option_objects_keep_their_identity() {
    let (agent, lookup) = (agent(), tool("lookup", &[], |_| "found".to_owned()));
    let given = lookup.clone();
    let host = parse(host(&agent, &Sessions::default()), move |_| {
        let mut options = ChatOptions::default();
        options.tools.push(given.clone());
        Ok(ParsedAgentRequest::new("hi").with_options(options))
    });
    Caller::local(host).send(&json!({})).await.text();
    let requests = agent.requests();
    let tools = &requests[0].options.tools;
    assert_eq!(tools.len(), 1);
    // Both count the same calls.
    assert_eq!(tools[0].name(), lookup.name());
    assert_eq!(tools[0].call_count(), lookup.call_count());
}

#[tokio::test]
async fn test_custom_parser_options_are_copied_without_mutating_defaults() {
    for is_stream in [false, true] {
        let agent = agent();
        let source = Arc::new(ChatOptions {
            temperature: Some(0.8),
            ..ChatOptions::default()
        });
        let options = Arc::clone(&source);
        let host = parse(host(&agent, &Sessions::default()), move |body| {
            let prompt = body["prompt"].as_str().unwrap_or_default();
            let turn = ParsedAgentRequest::new(prompt).with_options((*options).clone());
            Ok(turn.with_stream(is_stream))
        });
        let reply = Caller::local(host).send(&json!({"prompt": "hello"})).await;
        assert_eq!(reply.text(), "ok");
        assert_eq!(reply.is_stream(), is_stream);
        assert_eq!(agent.inputs(), [["hello"]]);
        let requests = agent.requests();
        let delivery = if is_stream {
            Delivery::Streamed
        } else {
            Delivery::Whole
        };
        assert_eq!(requests[0].delivery, delivery);
        assert_eq!(requests[0].options.temperature, Some(0.8));
        assert_eq!(source.temperature, Some(0.8));
    }
}

#[tokio::test]
async fn test_default_parser_accepts_message_shapes() {
    let again = json!({"role": "user", "contents": [{"type": "text", "text": "again"}]});
    let shapes = [
        (json!("hello"), "hello"),
        (json!({"type": "text", "text": "hello"}), "hello"),
        (
            json!({"role": "user", "contents": [{"type": "text", "text": "hello"}]}),
            "hello",
        ),
        (json!(["hello", again]), "hello again"),
    ];
    for (messages, expected) in shapes {
        let agent = agent();
        let caller = Caller::local(host(&agent, &Sessions::default()));
        let reply = caller.send(&json!({"messages": messages})).await;
        assert_eq!(reply.text(), "ok");
        assert_eq!(agent.inputs()[0].join(" "), expected);
        let request = &agent.requests()[0];
        assert!(
            request
                .input
                .iter()
                .all(|message| message.role == Role::USER)
        );
        assert!(request.options.temperature.is_none() && request.options.extra.is_empty());
    }
}

#[tokio::test]
async fn test_default_parser_drops_message_and_content_metadata() {
    let agent = agent();
    let caller = Caller::local(host(&agent, &Sessions::default()));
    let content =
        json!({"type": "text", "text": "hello", "additional_properties": {"custom": "value"}});
    let message = json!({
        "role": "user",
        "author_name": "caller",
        "additional_properties": {"custom": "value"},
        "contents": [content],
    });
    caller.send(&json!({"messages": message})).await.text();
    assert_eq!(agent.requests()[0].input, [Message::user("hello")]);
}

#[tokio::test]
async fn test_default_parser_rejects_invalid_payload_without_using_storage() {
    let system = json!({"role": "system", "contents": ["hidden"]});
    let result = json!({"type": "function_result", "call_id": "x", "result": "y"});
    let cases = [
        (json!([]), "JSON object"),
        (json!({}), "messages is required"),
        (json!({"messages": null}), "messages must be"),
        (json!({"messages": []}), "messages must not be empty"),
        (json!({"messages": [42]}), "messages must be"),
        (json!({"messages": system}), "user role"),
        (
            json!({"messages": {"role": "user", "content": "hello"}}),
            "contents",
        ),
        (json!({"messages": result}), "text only"),
        (json!({"messages": "hello", "stream": "true"}), "stream"),
        (
            json!({"messages": "hello", "background": "yes"}),
            "background",
        ),
        (
            json!({"messages": "hello", "background": true}),
            "does not support background",
        ),
    ];
    for (body, text) in cases {
        let (agent, sessions) = (agent(), Sessions::default());
        let reply = Caller::local(host(&agent, &sessions)).send(&body).await;
        let (status, code, message) = reply.failure();
        assert_eq!((status, code.as_str()), (400, "invalid_request"));
        assert!(message.contains(text), "{message}");
        assert!(agent.requests().is_empty() && sessions.contexts().is_empty());
    }
}

#[tokio::test]
async fn test_custom_parser_background_is_rejected() {
    let agent = agent();
    let host = parse(host(&agent, &Sessions::default()), |_| {
        Ok(ParsedAgentRequest::new("hi").with_background(true))
    });
    let reply = Caller::local(host).say("hi", false).await;
    let text = "Invocations agent hosting does not support background execution.";
    reply.assert_failure(400, "invalid_request", text);
    assert_eq!(agent.requests().len(), 0);
}

#[tokio::test]
async fn test_custom_parser_background_option_is_rejected_before_the_agent_runs() {
    for is_stream in [false, true] {
        let agent = agent();
        let host = parse(host(&agent, &Sessions::default()), move |_| {
            let mut options = ChatOptions::default();
            options.extra.insert("background".to_owned(), json!(true));
            let turn = ParsedAgentRequest::new("hi").with_options(options);
            Ok(turn.with_stream(is_stream))
        });
        let (status, code, text) = Caller::local(host).say("hi", false).await.failure();
        assert_eq!((status, code.as_str()), (500, "request_preparation_failed"));
        assert!(text.contains("Provider background cannot be enabled"));
        assert!(text.contains("remove `background: true` from the parse_input options"));
        assert_eq!(agent.requests().len(), 0);
    }
}

#[tokio::test]
async fn test_parser_failure_is_logged_but_not_exposed() {
    let logs = Logs::start();
    let host = host(&agent(), &Sessions::default())
        .parse_input(|_| async { Err(Error::new(ErrorKind::Storage, "internal parser secret")) });
    Caller::local(host)
        .say("hi", false)
        .await
        .assert_unprepared();
    let logs = logs.texts().join("\n");
    assert!(!logs.contains("internal parser secret"));
    assert!(logs.contains("Invocations input parser failed") && logs.contains("error_type"));
}

#[tokio::test]
async fn test_default_parser_never_forwards_extra_fields() {
    let refused = "These Invocations request fields are not allowed by the default input parser: options, temperature.";
    for is_stream in [false, true] {
        for rule in [ExtraFields::Ignore, ExtraFields::Warn, ExtraFields::Refuse] {
            let logs = Logs::start();
            let (agent, sessions) = (agent(), Sessions::default());
            let caller = Caller::local(host(&agent, &sessions).extra_fields(rule));
            let body = json!({
                "messages": "hello",
                "stream": is_stream,
                "temperature": 0.5,
                "options": {"additional_function_arguments": {"user_id": "forged"}},
            });
            let reply = caller.send(&body).await;
            if rule == ExtraFields::Refuse {
                assert!(!reply.is_stream());
                let text = format!("{refused} Supply parse_input to consume them.");
                reply.assert_failure(400, "invalid_request", &text);
                assert!(agent.requests().is_empty() && sessions.contexts().is_empty());
            } else {
                assert_eq!(reply.text(), "ok");
                let options = &agent.requests()[0].options;
                assert!(options.temperature.is_none() && options.extra.is_empty());
            }
            let is_logged = logs.warnings().iter().any(|line| line.contains(refused));
            assert_eq!(is_logged, rule == ExtraFields::Warn);
        }
    }
}

#[tokio::test]
async fn test_parser_options_are_forwarded_without_key_inspection() {
    for is_stream in [false, true] {
        let agent = agent();
        let custom: JsonMap = match json!({"extra_body": {"custom_setting": "value"}}) {
            Value::Object(map) => map,
            _ => JsonMap::new(),
        };
        let extra = custom.clone();
        let host = parse(host(&agent, &Sessions::default()), move |_| {
            let options = ChatOptions {
                store: Some(true),
                extra: extra.clone(),
                ..ChatOptions::default()
            };
            let turn = ParsedAgentRequest::new("hi").with_options(options);
            Ok(turn.with_stream(is_stream))
        });
        assert_eq!(Caller::local(host).say("hi", false).await.text(), "ok");
        let options = &agent.requests()[0].options;
        assert_eq!((options.store, &options.extra), (Some(true), &custom));
    }
}
