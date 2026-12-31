//! Services with fields of their own.
//!
//! Python has two functions for this: one reads an answer, and one writes a message. Here both are methods of a dialect.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{
    ChatResponse, Content, ContentKind, JsonMap, Message, ReasoningContent, Result, Role,
};
use agent_framework_openai::completions::CompletionDialect;
use serde_json::{Value, json};

use crate::answers::types;
use crate::completions::{
    client_with, completion, delta, events, message, read_with, stream_with, written,
};
use crate::requests::assistant;

const FIELD: &str = "_source_reasoning_field";

/// The service has the reasoning in the field `reasoning`, and wants it back there.
struct Vllm;

fn marked(text: &str) -> Content {
    Content::reasoning(text).with_property(FIELD, "reasoning")
}

impl CompletionDialect for Vllm {
    fn contents(&self, message: &Value, contents: &mut Vec<Content>) -> Result<()> {
        let text = message["reasoning"].as_str();
        contents.extend(text.filter(|text| !text.is_empty()).map(marked));
        Ok(())
    }

    /// Each marked reasoning became one message with only its text. The last message gets the text in the field of the service.
    fn message(&self, message: &Message, written: &mut Vec<JsonMap>) -> Result<()> {
        let mut all = String::new();
        for content in &message.contents {
            let is_marked = content.additional_properties.contains_key(FIELD);
            let Some(reasoning) = content.as_reasoning().filter(|_| is_marked) else {
                continue;
            };
            let text = reasoning.text.clone().unwrap_or_default();
            let place = written.iter().position(|it| {
                !it.contains_key("tool_calls") && it.get("content") == Some(&json!(text))
            });
            if let Some(place) = place {
                written.remove(place);
            }
            all.push_str(&text);
        }
        if let Some(last) = written.last_mut().filter(|_| !all.is_empty()) {
            last.insert("reasoning".into(), all.into());
        }
        Ok(())
    }
}

fn only(answer: ChatResponse) -> Message {
    let [message] = <[_; 1]>::try_from(answer.messages).unwrap();
    message
}

fn reasonings(contents: &[Content]) -> Vec<&ReasoningContent> {
    contents.iter().filter_map(Content::as_reasoning).collect()
}

fn write_one(dialect: impl CompletionDialect + 'static, message: Message) -> Value {
    let [message] = <[_; 1]>::try_from(written(&client_with(dialect), &[message])).unwrap();
    message
}

#[test]
fn test_response_parser_hook_transforms_contents() {
    let body = completion(json!({
        "role": "assistant",
        "content": "Answer.",
        "reasoning": "Thinking...",
    }));
    let message = only(read_with(Vllm, &body).unwrap());
    let [reasoning] = reasonings(&message.contents)[..] else {
        panic!("{message:?}")
    };
    assert_eq!(reasoning.text.as_deref(), Some("Thinking..."));
}

#[test]
fn test_response_parser_hook_streaming() {
    let piece = delta(json!({"role": "assistant", "content": null, "reasoning": "step 1"}));
    let read = stream_with(Vllm, events(&[piece]));
    let [reasoning] = reasonings(&read.updates[0].contents)[..] else {
        panic!("{:?}", read.updates)
    };
    assert_eq!(reasoning.text.as_deref(), Some("step 1"));
}

/// Adds a field to each message, and writes down the roles.
struct Gateway(Arc<Mutex<Vec<Role>>>);

impl CompletionDialect for Gateway {
    fn message(&self, message: &Message, written: &mut Vec<JsonMap>) -> Result<()> {
        self.0.lock().unwrap().push(message.role.clone());
        for message in written {
            message.insert("gateway_field".into(), "required".into());
        }
        Ok(())
    }
}

#[test]
fn test_message_preparer_hook_transforms_messages() {
    assert_eq!(
        write_one(Gateway(Arc::default()), Message::assistant("hi")),
        json!({"role": "assistant", "content": "hi", "gateway_field": "required"})
    );
}

#[test]
fn test_message_preparer_hook_runs_for_system_and_developer() {
    for role in [Role::SYSTEM, Role::DEVELOPER] {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let message = Message::new(role.clone(), vec![Content::text("sys")]);
        let sent = write_one(Gateway(Arc::clone(&seen)), message);
        // The last message is the one of the helper.
        assert_eq!(*seen.lock().unwrap(), [role.clone(), Role::USER]);
        assert_eq!(
            sent,
            json!({"role": role.as_str(), "content": "sys", "gateway_field": "required"})
        );
    }
}

#[test]
fn test_message_preparer_correlation_does_not_drop_same_text_answer() {
    let same = "same text";
    let message = assistant(vec![Content::text(same), marked(same)]);
    assert_eq!(
        write_one(Vllm, message),
        json!({"role": "assistant", "content": same, "reasoning": same})
    );
}

#[test]
fn test_hooks_roundtrip_vllm_reasoning() {
    let body = completion(json!({
        "role": "assistant",
        "content": "42.",
        "reasoning": "Because reasons.",
    }));
    let message = only(read_with(Vllm, &body).unwrap());
    let shown = reasonings(&message.contents);
    assert_eq!(shown[0].text.as_deref(), Some("Because reasons."));
    assert_eq!(
        write_one(Vllm, message),
        json!({"role": "assistant", "content": "42.", "reasoning": "Because reasons."})
    );
}

/// The service has the reasoning in the field `reasoning_content`. A person does not see it.
struct Hidden;

impl CompletionDialect for Hidden {
    fn contents(&self, message: &Value, contents: &mut Vec<Content>) -> Result<()> {
        if message["reasoning_content"].is_string() {
            contents.push(Content::from(ReasoningContent {
                protected_data: Some(message["reasoning_content"].to_string()),
                ..ReasoningContent::default()
            }));
        }
        Ok(())
    }

    fn message(&self, _: &Message, written: &mut Vec<JsonMap>) -> Result<()> {
        for message in written {
            if let Some(reasoning) = message.remove("reasoning_details") {
                message.insert("reasoning_content".into(), reasoning);
            }
        }
        Ok(())
    }
}

#[test]
fn test_hooks_roundtrip_reasoning_content_with_text_and_function_call_keeps_single_assistant_message()
 {
    let message = json!({
        "role": "assistant",
        "content": "I'll check the weather in New York City for you.",
        "tool_calls": [{
            "id": "call_repro_0001",
            "type": "function",
            "function": {"name": "get_weather", "arguments": "{\"location\": \"New York City\"}"},
        }],
        "reasoning_content": "The user wants the weather, so I should call get_weather.",
    });
    let answer = read_with(Hidden, &completion(message.clone())).unwrap();
    assert_eq!(write_one(Hidden, only(answer)), message);
}

#[test]
fn test_message_preparer_hook_reasoning_text_before_function_call_is_not_swallowed() {
    let call = Content::function_call("call_1", "get_weather", "{}");
    let sent = write_one(Vllm, assistant(vec![marked("Need the tool."), call]));
    assert!(sent.get("content").is_none(), "{sent}");
    assert_eq!(sent["tool_calls"][0]["id"], "call_1");
    assert_eq!(sent["reasoning"], "Need the tool.");
}

#[test]
fn test_no_hooks_keeps_default_behavior() {
    let message = message(json!({
        "role": "assistant",
        "content": "Answer.",
        "reasoning": "ignored without a parser",
        "reasoning_details": [{"type": "reasoning.text", "text": "opaque"}],
    }));
    let [reasoning] = reasonings(&message.contents)[..] else {
        panic!("{message:?}")
    };
    assert_eq!(reasoning.text, None);
    assert!(reasoning.protected_data.is_some());
}

fn chunked() -> Value {
    json!({"role": "assistant", "content": [
        {"type": "thinking", "thinking": [{"type": "text", "text": "reasoning"}]},
        {"type": "text", "text": "answer"},
    ]})
}

#[test]
fn test_default_parsing_skips_non_string_content() {
    let contents = message(chunked()).contents;
    let is_text = |it: &Content| matches!(it.kind, ContentKind::Text(_));
    assert!(!contents.iter().any(is_text), "{contents:?}");
}

/// The text of the service is a list.
struct Parts;

impl CompletionDialect for Parts {
    fn contents(&self, message: &Value, contents: &mut Vec<Content>) -> Result<()> {
        for part in message["content"].as_array().into_iter().flatten() {
            if part["type"] == "text" {
                contents.push(Content::text(part["text"].as_str().unwrap()));
            } else {
                let texts = part["thinking"].as_array().unwrap().iter();
                let text: String = texts.filter_map(|it| it["text"].as_str()).collect();
                contents.push(Content::reasoning(text));
            }
        }
        Ok(())
    }
}

#[test]
fn test_response_parser_can_expand_chunked_content() {
    let contents = only(read_with(Parts, &completion(chunked())).unwrap()).contents;
    assert_eq!(types(&contents), ["text_reasoning", "text"]);
    assert_eq!(reasonings(&contents)[0].text.as_deref(), Some("reasoning"));
    assert_eq!(contents[1].as_text(), Some("answer"));
}
