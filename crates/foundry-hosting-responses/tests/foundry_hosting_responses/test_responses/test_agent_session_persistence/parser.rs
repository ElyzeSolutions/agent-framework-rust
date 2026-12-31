//! A parser of the program.

use std::sync::{Arc, Mutex};

use agent_framework_core::ChatOptions;
use agent_framework_core::types::{Error, ErrorKind, Message};
use agent_framework_foundry_hosting::{AgentSource, InvalidHostedRequest, ParsedAgentRequest};
use agent_framework_foundry_hosting_responses::{HistorySource, ResponsesRequest};
use agent_framework_openai::client::OpenAiChatClient;
use agent_framework_testkit::{ActingAgent, FakeClient, FakeTransport, HttpReply, Logs, tool};
use serde_json::{Value, json};

use crate::support::models::{chat, extra, heard, kept, recording, shared, with_options};
use crate::support::{Caller, content, host, host_of, parse_with, says};

fn given(request: &ResponsesRequest) -> String {
    format!("parsed: {}", request.raw_request["input"].as_str().unwrap())
}

#[tokio::test]
async fn test_parse_input_supplies_run_options_and_current_messages() {
    let client = recording();
    let defaults = ChatOptions {
        temperature: Some(0.2),
        max_tokens: Some(256),
        ..ChatOptions::default()
    };
    let seen: Arc<Mutex<Vec<Arc<str>>>> = Arc::default();
    let ids = Arc::clone(&seen);
    let host = host_of(shared(with_options(&client, &defaults)));
    let host = host.parse_input(move |request| {
        ids.lock().unwrap().push(Arc::clone(&request.response_id));
        async move {
            let mut options = extra("reasoning", json!({"effort": "high"}));
            options.temperature = request.options()?.temperature;
            Ok(ParsedAgentRequest::new(given(&request)).with_options(options))
        }
    });
    let more = json!({"temperature": 0.8});
    let reply = Caller::local(host).say_with("hello", false, more).await;
    reply.complete();
    let request = &client.requests()[0];
    assert_eq!(request.options.temperature, Some(0.8));
    assert_eq!(
        request.options.extra["reasoning"],
        json!({"effort": "high"})
    );
    assert_eq!(request.options.max_tokens, Some(256));
    assert_eq!(heard(&client), [["parsed: hello"]]);
    assert_eq!(*seen.lock().unwrap(), [Arc::from(reply.id())]);
}

#[tokio::test]
async fn test_callbacks_normalize_options_only_when_consumed() {
    let choice = json!({"type": "web_search_preview"});
    for is_factory in [false, true] {
        for reads in [false, true] {
            let agent = says("done");
            let read = move |request: &ResponsesRequest| {
                assert_eq!(
                    request.raw_request["tool_choice"]["type"],
                    "web_search_preview"
                );
                assert_eq!(request.input_text(), "hello");
                if reads {
                    request.options()?;
                }
                Ok(ChatOptions::default())
            };
            let host = if is_factory {
                let agent = agent.clone();
                host_of(AgentSource::from_factory(
                    move |request: Arc<ResponsesRequest>| {
                        let agent = read(&request).map(|_| agent.clone());
                        async move { agent }
                    },
                ))
            } else {
                parse_with(host(&agent), read)
            };
            let more = json!({"tool_choice": choice});
            let reply = Caller::local(host).say_with("hello", false, more).await;
            if reads {
                reply.assert_failed("cannot be represented by ChatOptions");
            } else {
                reply.complete();
            }
        }
    }
}

#[tokio::test]
async fn test_parse_input_messages_follow_stored_history() {
    for is_stored in [false, true] {
        for is_stream in [false, true] {
            let client = recording();
            let host = host_of(shared(chat(&client).build().unwrap()));
            let host = host
                .parse_input(|request| async move { Ok(ParsedAgentRequest::new(given(&request))) });
            let caller = Caller::local(host);
            let first = caller.say("first", false).await;
            let more = json!({"previous_response_id": first.id(), "store": is_stored});
            caller.say_with("second", is_stream, more).await.complete();
            let expected = ["parsed: first", "recorded", "parsed: second"];
            assert_eq!(heard(&client)[1], expected);
        }
    }
}

#[tokio::test]
async fn test_parsed_message_metadata_and_labels_survive_history() {
    let label = json!({"integrity": "untrusted"});
    let first = Message::user("parsed")
        .with_author("mailbot")
        .with_id("m1")
        .with_property("security_label", json!({"source": "mail"}));
    let second = Message::user("labeled")
        .with_author("external")
        .with_id("labeled-id")
        .with_property("source", "external")
        .with_property("security_label", label.clone());
    let client = recording();
    let (host, sessions) = kept(chat(&client).build().unwrap(), HistorySource::Host);
    let host = host.parse_input(move |_| {
        let messages = vec![first.clone(), second.clone()];
        async move { Ok(ParsedAgentRequest::new(messages)) }
    });
    let caller = Caller::local(host);
    let reply = caller.say("first", false).await;
    assert!(sessions.get(&reply.id()).is_some());
    caller.follow("second", false, &reply).await.complete();
    for request in client.requests() {
        let mut messages = request.messages.visible();
        let (first, second) = (messages.next().unwrap(), messages.next().unwrap());
        assert_eq!(first.author_name.as_deref(), Some("mailbot"));
        assert_eq!(first.message_id.as_deref(), Some("m1"));
        let mark = &first.additional_properties["security_label"];
        assert_eq!(mark, &json!({"source": "mail"}));
        assert_eq!(second.text(), "labeled");
        assert_eq!(second.additional_properties["security_label"], label);
        assert_eq!(second.author_name.as_deref(), Some("external"));
        assert_eq!(second.message_id.as_deref(), Some("labeled-id"));
        assert_eq!(second.additional_properties["source"], "external");
    }
}

#[tokio::test]
async fn test_parser_can_report_client_errors() {
    for is_stream in [false, true] {
        let host = host(&says("hi")).parse_input(|_| async {
            Err::<ParsedAgentRequest, Error>(
                InvalidHostedRequest::new("prompt must be a string").into(),
            )
        });
        let more = json!({"store": false});
        let reply = Caller::local(host).say_with("bad", is_stream, more).await;
        reply.assert_failure("invalid_prompt", "prompt must be a string");
    }
}

/// Sends a request to a host whose parser puts a question of a tool into the input.
pub(super) async fn asks_in_input(client: &FakeClient) {
    let question = content(json!({
        "type": "function_approval_request",
        "id": "apr_test",
        "function_call": {
            "type": "function_call", "call_id": "call_1", "name": "delete_file", "arguments": "{\"path\": \"/foo\"}",
        },
    }));
    let mut message = Message::user("safe")
        .with_author("source")
        .with_property("label", "untrusted");
    message.contents.push(question);
    let host = host_of(shared(chat(client).build().unwrap()));
    let host = host.parse_input(move |_| {
        let message = message.clone();
        async move { Ok(ParsedAgentRequest::new(message)) }
    });
    let more = json!({"store": false});
    let reply = Caller::local(host).say_with("hello", false, more).await;
    reply.complete();
}

#[tokio::test]
async fn test_parser_option_objects_keep_their_identity() {
    let given = tool("lookup", &[], |_| "found".to_owned());
    let agent = says("ok");
    let host = parse_with(host(&agent), move |_| {
        Ok(ChatOptions {
            tools: vec![given.clone()],
            ..ChatOptions::default()
        })
    });
    let more = json!({"store": false});
    let reply = Caller::local(host).say_with("hi", false, more).await;
    reply.complete();
    let options = &agent.requests()[0].options;
    assert_eq!(options.tools.len(), 1);
    assert_eq!(options.tools[0].name(), "lookup");
}

#[tokio::test]
async fn test_parse_input_history_rejects_a_capped_partial_input_group() {
    let host = host_of(shared(chat(&recording()).build().unwrap()));
    let host = host.most_history_items(2).parse_input(|_| async {
        let messages = ["parsed first", "parsed second"].map(Message::user);
        Ok(ParsedAgentRequest::new(messages.to_vec()))
    });
    let caller = Caller::local(host);
    let input = json!([
        {"role": "user", "content": "first"}, {"role": "user", "content": "second"},
    ]);
    let first = caller.send(json!({"input": input})).await;
    let second = caller.follow("next", false, &first).await;
    second.assert_failed("only partially present");
}

#[tokio::test]
async fn test_parse_input_contract_failures_are_public() {
    // A parser cannot give a value of another type.
    let stream = ParsedAgentRequest::new("x").with_stream(true);
    let mut background = ParsedAgentRequest::new("x");
    background.background = Some(true);
    for (parsed, text) in [
        (stream, "ParsedHostedAgentRequest.stream=true"),
        (background, "ParsedHostedAgentRequest.background=true"),
    ] {
        let agent = says("hi");
        let host = host(&agent).parse_input(move |_| {
            let parsed = parsed.clone();
            async move { Ok(parsed) }
        });
        let more = json!({"store": false});
        let reply = Caller::local(host).say_with("one shot", false, more).await;
        reply.assert_failed(text);
        assert!(agent.requests().is_empty());
    }
}

#[tokio::test]
async fn test_parse_input_failure_is_sanitized() {
    const SECRET: &str = "parse-input-secret at C:\\sensitive\\parse_input.py";
    let logs = Logs::start();
    let agent = says("hi");
    let host = host(&agent).parse_input(|_| async {
        Err::<ParsedAgentRequest, Error>(Error::new(ErrorKind::Other, SECRET))
    });
    let more = json!({"store": false});
    let reply = Caller::local(host).say_with("one shot", false, more).await;
    reply.assert_broken();
    assert!(!reply.body.contains("parse-input-secret"));
    let lines = logs.texts().join("\n");
    assert!(!lines.contains("parse-input-secret"));
    assert!(lines.contains(&reply.id()), "{lines}");
    assert!(lines.contains("Other"), "{lines}");
    assert!(agent.requests().is_empty());
}

#[tokio::test]
async fn test_extra_body_is_ignored_on_requests_and_forwarded_from_parser_options() {
    let answer = json!({
        "id": "resp_inner", "object": "response", "created_at": 0, "model": "test-model", "status": "completed", "output": [],
    });
    let event = json!({"type": "response.completed", "sequence_number": 1, "response": answer});
    let sse = format!("event: response.completed\ndata: {event}\n\n");
    let reply = HttpReply::status(http::StatusCode::OK, sse);
    let transport =
        FakeTransport::new().otherwise(reply.with_header("content-type", "text/event-stream"));
    let client = OpenAiChatClient::builder()
        .model("test-model")
        .api_key("test-key")
        .transport(transport.clone())
        .build()
        .unwrap();
    let agent = agent_framework_agent::ChatAgent::builder(client);
    let agent = agent.build().unwrap();
    let more = json!({"store": false, "extra_body": {"temperature": 0.1}});
    let caller = Caller::local(host_of(shared(agent.clone())));
    caller.say_with("safe", false, more).await.complete();
    let host = parse_with(host_of(shared(agent)), |_| {
        Ok(extra("extra_body", json!({"custom_setting": "value"})))
    });
    let more = json!({"store": false});
    let caller = Caller::local(host);
    caller.say_with("parsed", false, more).await.complete();
    let sent = transport.bodies();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0]["store"], false);
    assert_eq!(
        (&sent[0]["temperature"], &sent[0]["extra_body"]),
        (&Value::Null, &Value::Null)
    );
    assert_eq!(sent[1]["store"], false);
    assert_eq!(sent[1]["custom_setting"], "value");
}

/// Each agent of Rust gets options, so an agent of somebody else gets the ones of the parser too.
#[tokio::test]
async fn test_parse_input_options_forwarded_to_custom_agent_that_accepts_options() {
    let agent = ActingAgent::streaming(&["ok"]);
    let host = host(&agent).history(HistorySource::Agent);
    let host = host.parse_input(|_| async {
        let options = ChatOptions {
            temperature: Some(0.8),
            ..ChatOptions::default()
        };
        Ok(ParsedAgentRequest::new("hello").with_options(options))
    });
    Caller::local(host).say("hello", false).await.complete();
    assert_eq!(agent.requests()[0].options.temperature, Some(0.8));
    assert_eq!(agent.inputs(), [["hello"]]);
}
