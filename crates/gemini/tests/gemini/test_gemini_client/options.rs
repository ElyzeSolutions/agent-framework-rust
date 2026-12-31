use agent_framework_core::ChatOptions;
use agent_framework_core::types::ErrorKind;
use serde_json::{Value, json};

use crate::service::{client, config, hello, open};

#[test]
fn test_prepare_config_temperature() {
    let options = ChatOptions {
        temperature: Some(0.3),
        ..ChatOptions::default()
    };
    assert_eq!(config(options), json!({"temperature": 0.3}));
}

#[test]
fn test_prepare_config_max_tokens() {
    let options = ChatOptions {
        max_tokens: Some(512),
        ..ChatOptions::default()
    };
    assert_eq!(config(options), json!({"maxOutputTokens": 512}));
}

#[test]
fn test_prepare_config_top_p_and_top_k() {
    let options = ChatOptions {
        top_p: Some(0.9),
        ..open(json!({"top_k": 40}))
    };
    assert_eq!(config(options), json!({"topP": 0.9, "topK": 40}));
}

#[test]
fn test_prepare_config_stop_sequences() {
    let options = ChatOptions {
        stop: Some(vec!["END".into(), "STOP".into()]),
        ..ChatOptions::default()
    };
    assert_eq!(config(options), json!({"stopSequences": ["END", "STOP"]}));
}

#[test]
fn test_prepare_config_stop_single_string() {
    assert_eq!(
        config(open(json!({"stop": "END"}))),
        json!({"stopSequences": ["END"]})
    );
}

#[test]
fn test_prepare_config_seed() {
    let options = ChatOptions {
        seed: Some(42),
        ..ChatOptions::default()
    };
    assert_eq!(config(options), json!({"seed": 42}));
}

#[test]
fn test_prepare_config_frequency_and_presence_penalty() {
    let options = ChatOptions {
        frequency_penalty: Some(0.5),
        presence_penalty: Some(0.2),
        ..ChatOptions::default()
    };
    let expected = json!({"frequencyPenalty": 0.5, "presencePenalty": 0.2});
    assert_eq!(config(options), expected);
}

#[test]
fn test_prepare_config_unknown_key_is_forwarded() {
    let config = config(open(json!({"some_future_param": "value"})));
    assert_eq!(config, json!({"someFutureParam": "value"}));
}

#[test]
fn test_thinking_config_budget() {
    let config = config(open(json!({"thinking_config": {"thinking_budget": 1024}})));
    assert_eq!(config, json!({"thinkingConfig": {"thinkingBudget": 1024}}));
}

#[test]
fn test_thinking_config_level() {
    let config = config(open(json!({"thinking_config": {"thinking_level": "HIGH"}})));
    assert_eq!(config, json!({"thinkingConfig": {"thinkingLevel": "HIGH"}}));
}

#[test]
fn test_candidate_count_other_than_one_is_rejected() {
    for count in [json!(0), json!("0"), json!(2), json!("2"), json!(-1)] {
        let request = hello(open(json!({"candidate_count": count})));
        let error = client().prepare(&request).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
        assert!(error.message().contains("candidate_count"));
    }
}

#[test]
fn test_candidate_count_one_passes_through_normalized() {
    for count in [json!(1), json!("1")] {
        let config = config(open(json!({"candidate_count": count})));
        assert_eq!(config, json!({"candidateCount": 1}));
    }
}

#[test]
fn test_candidate_count_absent_leaves_config_unset() {
    assert_eq!(config(ChatOptions::default()), Value::Null);
}
