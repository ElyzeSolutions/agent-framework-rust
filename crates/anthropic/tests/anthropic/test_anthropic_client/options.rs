//! Options of a request.

use agent_framework_core::types::{ErrorKind, JsonMap, Message};
use agent_framework_core::{ChatOptions, Instructions, ResponseFormat};
use agent_framework_testkit::Logs;
use serde_json::{Value, json};

use crate::requests::{MODEL, body_of, builder, client, hello, open, prepare, user_text};

fn is_missing(sent: &Value, fields: &[&str]) {
    for field in fields {
        assert!(sent.get(field).is_none(), "{field} is in {sent}");
    }
}

#[test]
fn test_prepare_options_basic() {
    let sent = body_of(ChatOptions {
        max_tokens: Some(100),
        ..ChatOptions::default()
    });
    assert_eq!(sent["model"], MODEL);
    assert_eq!(sent["max_tokens"], 100);
    assert_eq!(sent["messages"], json!([user_text("Hello")]));
}

fn instructed(system: Option<&str>, instructions: Option<Instructions>) -> Value {
    let mut messages: Vec<_> = system.into_iter().map(Message::system).collect();
    messages.push(Message::user("Hello"));
    let options = ChatOptions {
        instructions,
        ..ChatOptions::default()
    };
    let sent = prepare(messages, options).unwrap().to_json().unwrap();
    assert_eq!(sent["messages"], json!([user_text("Hello")]));
    is_missing(&sent, &["instructions"]);
    sent
}

#[test]
fn test_prepare_options_with_system_message() {
    let sent = instructed(Some("You are helpful."), None);
    assert_eq!(sent["system"], "You are helpful.");
}

#[test]
fn test_prepare_options_with_text_instructions_and_system_message() {
    let sent = instructed(Some("You are helpful."), Some("Be concise.".into()));
    assert_eq!(sent["system"], "Be concise.\n\nYou are helpful.");
}

#[test]
fn test_prepare_options_with_instructions() {
    let sent = instructed(None, Some("You are a helpful assistant".into()));
    assert_eq!(sent["model"], MODEL);
    assert_eq!(sent["max_tokens"], 1024);
    assert_eq!(sent["system"], "You are a helpful assistant");
}

fn cached() -> Value {
    json!({
        "type": "text", "text": "Stable instructions", "cache_control": {"type": "ephemeral", "ttl": "1h"},
    })
}

#[test]
fn test_prepare_options_with_structured_system_blocks() {
    let sent = instructed(None, Some(Instructions::Parts(vec![cached()])));
    assert_eq!(sent["system"], json!([cached()]));
}

#[test]
fn test_prepare_options_structured_system_blocks_reject_conflicts() {
    let messages = vec![Message::system("Generic system"), Message::user("Hello")];
    let parts = vec![json!({"type": "text", "text": "Structured"})];
    let options = ChatOptions {
        instructions: Some(Instructions::Parts(parts)),
        ..ChatOptions::default()
    };
    let error = prepare(messages, options).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("structured Anthropic instructions")
    );
}

#[test]
fn test_prepare_options_wraps_appended_text_instructions_as_system_blocks() {
    let instructions = Instructions::Parts(vec![cached()]);
    let instructions = instructions.join("Appended instructions".into());
    let sent = instructed(None, Some(instructions));
    let appended = json!({"type": "text", "text": "Appended instructions"});
    assert_eq!(sent["system"], json!([cached(), appended]));
}

/// Python also takes one block without a list. In Rust there is always a list.
#[test]
fn test_prepare_options_wraps_a_single_structured_mapping_as_system_blocks() {
    let block = json!({"type": "text", "text": "Stable instructions"});
    let sent = instructed(None, Some(Instructions::Parts(vec![block.clone()])));
    assert_eq!(sent["system"], json!([block]));
}

#[test]
fn test_prepare_options_with_stop_sequences() {
    let sent = body_of(ChatOptions {
        stop: Some(vec!["STOP".into(), "END".into()]),
        ..ChatOptions::default()
    });
    assert_eq!(sent["stop_sequences"], json!(["STOP", "END"]));
}

#[test]
fn test_option_translations_single_stop_string_becomes_list() {
    for (stop, expected) in [
        (json!("END"), json!(["END"])),
        (json!(["END", "STOP"]), json!(["END", "STOP"])),
    ] {
        let sent = body_of(open(json!({"stop": stop})));
        assert_eq!(sent["stop_sequences"], expected);
        is_missing(&sent, &["stop"]);
    }
}

#[test]
fn test_prepare_options_ignores_unsupported_sampling_options() {
    let logs = Logs::start();
    let sent = body_of(ChatOptions {
        temperature: Some(0.7),
        top_p: Some(0.9),
        ..open(json!({"top_k": 40}))
    });
    is_missing(&sent, &["temperature", "top_p", "top_k"]);
    let expected = "Ignoring unsupported Anthropic sampling options: temperature, top_p, top_k";
    let warnings = logs.warnings();
    assert!(
        warnings.iter().any(|line| line.contains(expected)),
        "{warnings:?}"
    );
}

#[test]
fn test_prepare_options_excludes_stream_option() {
    let sent = body_of(open(json!({"stream": true, "max_tokens": 100})));
    is_missing(&sent, &["stream"]);
    assert_eq!(sent["max_tokens"], 100);
}

fn betas(options: ChatOptions) -> Vec<String> {
    let body = client().prepare(&hello(options)).unwrap();
    is_missing(
        &body.to_json().unwrap(),
        &["additional_beta_flags", "betas"],
    );
    body.betas.into_iter().collect()
}

#[test]
fn test_prepare_betas_uses_only_required_default_flags() {
    assert_eq!(betas(ChatOptions::default()), ["mcp-client-2025-04-04"]);
}

#[test]
fn test_prepare_options_consumes_additional_beta_flags() {
    let flags = json!({"additional_beta_flags": ["extended-cache-ttl-2025-04-11"]});
    let expected = ["extended-cache-ttl-2025-04-11", "mcp-client-2025-04-04"];
    assert_eq!(betas(open(flags)), expected);
}

/// Python can take the flags as an argument too. In Rust there is one place, and the client can have flags for each request.
#[test]
fn test_prepare_options_drops_additional_beta_flags_passed_as_kwarg() {
    let builder = builder().model(MODEL).api_key("key");
    let client = builder.additional_beta_flags(["extended-cache-ttl-2025-04-11"]);
    let body = client
        .build()
        .unwrap()
        .prepare(&hello(ChatOptions::default()))
        .unwrap();
    is_missing(&body.to_json().unwrap(), &["additional_beta_flags"]);
    assert!(body.betas.contains("extended-cache-ttl-2025-04-11"));
}

#[test]
fn test_prepare_options_filters_internal_kwargs() {
    let internal = json!({
        "_function_middleware_pipeline": 1, "_chat_middleware_pipeline": 2, "_any_underscore_prefixed": 3,
        "thread": 4, "middleware": [5],
    });
    let sent = body_of(open(internal.clone()));
    let names: Vec<_> = crate::requests::map(internal).keys().cloned().collect();
    is_missing(&sent, &names.iter().map(String::as_str).collect::<Vec<_>>());
}

/// The name of the model can come with the first request, so a client without one is no error.
#[test]
fn test_prepare_options_missing_model() {
    let client = builder().model("").api_key("key").build().unwrap();
    let error = client.prepare(&hello(ChatOptions::default())).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(
        error
            .to_string()
            .contains("model must be a non-empty string")
    );
}

fn model_of(options: ChatOptions) {
    let client = builder()
        .model("another-model")
        .api_key("key")
        .build()
        .unwrap();
    let sent = client.prepare(&hello(options)).unwrap().to_json().unwrap();
    assert_eq!(sent["model"], "claude-test");
    is_missing(&sent, &["model_id"]);
}

#[test]
fn test_prepare_options_translates_model_option() {
    model_of(ChatOptions {
        model: Some("claude-test".into()),
        ..ChatOptions::default()
    });
}

#[test]
fn test_prepare_options_translates_model_kwarg() {
    model_of(open(json!({"model": "claude-test"})));
}

fn with_user(user: &str, metadata: &JsonMap) -> Value {
    body_of(ChatOptions {
        user: Some(user.into()),
        metadata: metadata.clone(),
        ..ChatOptions::default()
    })
}

#[test]
fn test_prepare_options_with_user_metadata() {
    let sent = with_user("user123", &JsonMap::new());
    is_missing(&sent, &["user"]);
    assert_eq!(sent["metadata"], json!({"user_id": "user123"}));
}

#[test]
fn test_prepare_options_user_metadata_no_override() {
    let metadata = crate::requests::map(json!({"user_id": "existing_user"}));
    let sent = with_user("user123", &metadata);
    assert_eq!(sent["metadata"]["user_id"], "existing_user");
}

#[test]
fn test_prepare_options_user_does_not_mutate_caller_metadata() {
    let metadata = crate::requests::map(json!({"trace": "t1"}));
    for user in ["alice", "bob"] {
        let sent = with_user(user, &metadata);
        assert_eq!(sent["metadata"], json!({"trace": "t1", "user_id": user}));
    }
    assert_eq!(Value::Object(metadata), json!({"trace": "t1"}));
}

fn format_of(format: Value) -> Value {
    let format = ResponseFormat::Other(crate::requests::map(format));
    formatted(format, json!({}))["format"].take()
}

fn formatted(format: ResponseFormat, extra: Value) -> Value {
    let mut sent = body_of(ChatOptions {
        response_format: Some(format),
        ..open(extra)
    });
    is_missing(&sent, &["response_format", "output_format"]);
    sent["output_config"].take()
}

fn closed(properties: Value) -> Value {
    json!({
        "type": "json_schema",
        "schema": {"type": "object", "properties": properties, "additionalProperties": false},
    })
}

#[test]
fn test_prepare_response_format_openai_style() {
    let schema = json!({"type": "object", "properties": {"name": {"type": "string"}}});
    let written = format_of(json!({"json_schema": {"schema": schema}}));
    assert_eq!(written, closed(json!({"name": {"type": "string"}})));
}

#[test]
fn test_prepare_response_format_does_not_modify_caller_schema() {
    let schema = json!({
        "type": "object", "properties": {"name": {"type": "string"}}, "additionalProperties": true,
    });
    let format = ResponseFormat::schema("answer", schema.clone());
    let written = formatted(format.clone(), json!({}));
    assert_eq!(written["format"]["schema"]["additionalProperties"], false);
    assert_eq!(format, ResponseFormat::schema("answer", schema));
}

#[test]
fn test_prepare_response_format_direct_schema() {
    let schema = json!({"type": "object", "properties": {"value": {"type": "number"}}});
    let written = format_of(json!({"schema": schema}));
    assert_eq!(written, closed(json!({"value": {"type": "number"}})));
}

#[test]
fn test_prepare_response_format_raw_schema() {
    let written =
        format_of(json!({"type": "object", "properties": {"count": {"type": "integer"}}}));
    assert_eq!(written, closed(json!({"count": {"type": "integer"}})));
}

#[derive(schemars::JsonSchema)]
#[expect(dead_code, reason = "only the schema of the type counts")]
struct Person {
    name: String,
    age: i64,
}

#[test]
fn test_prepare_response_format_pydantic_model() {
    let written = &formatted(ResponseFormat::of::<Person>(), json!({}))["format"];
    assert_eq!(written["type"], "json_schema");
    assert_eq!(written["schema"]["additionalProperties"], false);
    assert_eq!(written["schema"]["properties"]["name"]["type"], "string");
}

#[test]
fn test_prepare_options_uses_output_config_for_response_format() {
    let written = formatted(ResponseFormat::of::<Person>(), json!({}));
    assert_eq!(written["format"]["schema"]["additionalProperties"], false);
    let options = ChatOptions {
        response_format: Some(ResponseFormat::of::<Person>()),
        ..ChatOptions::default()
    };
    // The way without a beta feature.
    assert_eq!(betas(options), ["mcp-client-2025-04-04"]);
}

#[test]
fn test_prepare_options_preserves_caller_supplied_output_config_effort() {
    let extra = json!({"output_config": {"effort": "high"}});
    let written = formatted(ResponseFormat::of::<Person>(), extra);
    assert_eq!(written["effort"], "high");
    assert_eq!(written["format"]["type"], "json_schema");
    assert_eq!(
        written["format"]["schema"]["properties"]["name"]["type"],
        "string"
    );
}

#[test]
fn test_prepare_options_no_response_format_omits_output_config() {
    is_missing(
        &body_of(ChatOptions::default()),
        &["output_config", "output_format"],
    );
}
