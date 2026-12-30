//! The final answer as a value of a type.

use agent_framework_types::{
    AgentResponse, ChatResponse, Content, ErrorKind, Message, Result, Role,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{for_both, with_properties};

#[derive(Debug, PartialEq, Deserialize)]
struct Output {
    response: String,
}

fn greeting() -> Output {
    Output {
        response: "Hello".to_owned(),
    }
}

const HELLO: &str = r#"{"response": "Hello"}"#;
const SKILL: &str = r#"{"skill_name": "building-permit-compliance"}"#;

fn refusal(text: &str) -> Content {
    with_properties(
        Content::text(text),
        &json!({"model_output_kind": "refusal"}),
    )
}

fn assistant(contents: Vec<Content>) -> Message {
    Message::new(Role::ASSISTANT, contents)
}

#[test]
fn test_marked_refusal_text_is_excluded_from_structured_output() {
    let text = r#"{"should_not": "parse"}"#;
    let response = ChatResponse::from(assistant(vec![refusal(text)]));
    assert_eq!(response.text(), text);
    assert_eq!(response.parse::<Value>().unwrap(), None);
}

#[test]
fn test_namespaced_refusal_text_is_excluded_from_structured_output() {
    let text = r#"{"should_not": "parse"}"#;
    let properties = json!({"core": {"model_output_kind": "refusal"}});
    let content = with_properties(Content::text(text), &properties);
    let response = ChatResponse::from(assistant(vec![content]));
    assert_eq!(response.text(), text);
    assert_eq!(response.parse::<Value>().unwrap(), None);
}

#[test]
fn test_final_marked_refusal_does_not_fall_back_to_earlier_structured_output() {
    for_both!(Response, Update, Joiner => {
        let response = Response::new(vec![
            Message::assistant(r#"{"result": "stale"}"#),
            assistant(vec![refusal("I cannot provide a result.")]),
        ]);
        assert_eq!(response.parse::<Value>().unwrap(), None);
    });
}

#[test]
fn test_mixed_final_message_with_refusal_has_no_structured_output() {
    let contents = vec![
        Content::text(r#"{"result": "partial"}"#),
        refusal("I cannot continue."),
    ];
    let response = ChatResponse::from(assistant(contents));
    assert_eq!(response.parse::<Value>().unwrap(), None);
}

#[test]
fn test_chat_response_with_format() {
    let response = ChatResponse::from(Message::assistant(HELLO));
    assert_eq!(response.messages[0].role, "assistant");
    assert_eq!(response.messages[0].text(), HELLO);
    assert_eq!(response.text(), HELLO);
    assert_eq!(response.parse().unwrap(), Some(greeting()));
}

#[test]
fn test_chat_response_with_format_init() {
    let response = ChatResponse::new(vec![Message::assistant(HELLO)]);
    assert_eq!(response.text(), HELLO);
    // The answer stays, so a second question gives the same value.
    assert_eq!(response.parse().unwrap(), Some(greeting()));
    assert_eq!(response.parse().unwrap(), Some(greeting()));
}

#[test]
fn test_chat_response_with_mapping_response_format() {
    let response = ChatResponse::from(Message::assistant(HELLO));
    assert_eq!(
        response.parse().unwrap(),
        Some(json!({"response": "Hello"}))
    );
}

#[test]
fn test_chat_response_value_parses_split_structured_text_without_changing_message_text() {
    let parts = [r#"{ "respon"#, r#"se": "Hello" }"#].map(Content::text);
    let response = ChatResponse::from(assistant(parts.into()));
    assert_eq!(response.messages[0].text(), r#"{ "respon se": "Hello" }"#);
    assert_eq!(response.text(), r#"{ "respon se": "Hello" }"#);
    assert_eq!(response.parse().unwrap(), Some(greeting()));
}

#[test]
fn test_chat_response_value_parses_final_message_with_response_format() {
    let response = ChatResponse::new(vec![Message::assistant(SKILL), Message::assistant(HELLO)]);
    assert_eq!(response.text(), format!("{SKILL}\n{HELLO}"));
    assert_eq!(response.parse().unwrap(), Some(greeting()));
}

#[test]
fn test_agent_response_value_parses_split_structured_text_without_changing_message_text() {
    let parts = [r#"{"response": "Hel"#, r#"lo"}"#].map(Content::text);
    let response = AgentResponse::from(assistant(parts.into()));
    assert_eq!(response.messages[0].text(), r#"{"response": "Hel lo"}"#);
    assert_eq!(response.text(), r#"{"response": "Hel lo"}"#);
    assert_eq!(response.parse().unwrap(), Some(greeting()));
}

#[test]
fn test_agent_response_value_parses_final_message_with_response_format() {
    let response = AgentResponse::new(vec![Message::assistant(SKILL), Message::assistant(HELLO)]);
    assert_eq!(response.text(), format!("{SKILL}\n{HELLO}"));
    assert_eq!(response.parse().unwrap(), Some(greeting()));
}

#[test]
fn test_chat_response_value_handles_text_content_without_text() {
    let content: Content = serde_json::from_value(json!({"type": "text"})).unwrap();
    let response = ChatResponse::from(assistant(vec![content]));
    assert_eq!(response.parse::<Output>().unwrap(), None);
}

#[test]
fn test_agent_response_mapping_value_parses_final_message() {
    let response = AgentResponse::new(vec![Message::assistant(SKILL), Message::assistant(HELLO)]);
    assert_eq!(
        response.parse().unwrap(),
        Some(json!({"response": "Hello"}))
    );
}

fn with_tool_output() -> Vec<Message> {
    let output = Content::text("tool output is not structured JSON");
    vec![Message::assistant(HELLO), Message::tool(vec![output])]
}

#[test]
fn test_chat_response_value_ignores_trailing_non_assistant_message() {
    let response = ChatResponse::new(with_tool_output());
    assert_eq!(response.parse().unwrap(), Some(greeting()));
}

#[test]
fn test_agent_response_value_ignores_trailing_non_assistant_message() {
    let response = AgentResponse::new(with_tool_output());
    assert_eq!(response.parse().unwrap(), Some(greeting()));
}

#[test]
fn test_parse_structured_response_value_empty_text_with_pydantic_model() {
    assert_eq!(ChatResponse::default().parse::<Output>().unwrap(), None);
}

#[test]
fn test_parse_structured_response_value_empty_text_with_mapping() {
    assert_eq!(ChatResponse::default().parse::<Value>().unwrap(), None);
}

#[test]
fn test_chat_response_value_with_empty_text_and_response_format() {
    let response = ChatResponse::from(Message::assistant(""));
    assert_eq!(response.parse::<Output>().unwrap(), None);
}

#[test]
fn test_agent_response_value_with_empty_text_and_response_format() {
    let response = AgentResponse::from(Message::assistant(""));
    assert_eq!(response.parse::<Output>().unwrap(), None);
}

/// A type with a rule for each field.
#[derive(Debug, Deserialize)]
struct Strict {
    #[serde(rename = "id")]
    _id: Five,
    #[serde(rename = "name")]
    _name: LongName,
    #[serde(rename = "score")]
    _score: Score,
}

#[derive(Debug, Deserialize)]
#[serde(try_from = "i64")]
struct Five;

#[derive(Debug, Deserialize)]
#[serde(try_from = "String")]
struct LongName;

#[derive(Debug, Deserialize)]
#[serde(try_from = "i64")]
struct Score;

impl TryFrom<i64> for Five {
    type Error = &'static str;
    fn try_from(value: i64) -> Result<Self, Self::Error> {
        if value == 5 {
            Ok(Self)
        } else {
            Err("id must be 5")
        }
    }
}

impl TryFrom<String> for LongName {
    type Error = &'static str;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        if value.len() >= 10 {
            Ok(Self)
        } else {
            Err("name must have 10 letters")
        }
    }
}

impl TryFrom<i64> for Score {
    type Error = &'static str;
    fn try_from(value: i64) -> Result<Self, Self::Error> {
        if (1..=100).contains(&value) {
            Ok(Self)
        } else {
            Err("score must be 1 to 100")
        }
    }
}

/// `serde` stops at the first problem, so each answer has one.
fn wrong_answers() -> [(&'static str, &'static str); 3] {
    [
        (
            r#"{"id": 1, "name": "long enough", "score": 5}"#,
            "id must be 5",
        ),
        (
            r#"{"id": 5, "name": "test", "score": 5}"#,
            "name must have 10 letters",
        ),
        (
            r#"{"id": 5, "name": "long enough", "score": -5}"#,
            "score must be 1 to 100",
        ),
    ]
}

fn assert_refused(result: Result<Option<Strict>>, reason: &str) {
    let error = result.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains(reason), "{error}");
    assert!(error.downcast_ref::<serde_json::Error>().unwrap().is_data());
}

#[test]
fn test_chat_response_value_raises_on_invalid_schema() {
    for (text, reason) in wrong_answers() {
        assert_refused(ChatResponse::from(Message::assistant(text)).parse(), reason);
    }
}

#[test]
fn test_agent_response_value_raises_on_invalid_schema() {
    for (text, reason) in wrong_answers() {
        assert_refused(
            AgentResponse::from(Message::assistant(text)).parse(),
            reason,
        );
    }
}

#[test]
fn test_agent_response_value_validates_by_alias_only() {
    #[derive(Deserialize)]
    struct Aliased {
        #[serde(rename = "itemCount")]
        item_count: i64,
    }
    let response = AgentResponse::from(Message::assistant(r#"{"itemCount": 3}"#));
    assert_eq!(response.parse::<Aliased>().unwrap().unwrap().item_count, 3);
}

#[test]
fn test_agent_response_value_accepts_field_names_when_model_allows_it() {
    #[derive(Deserialize)]
    struct Named {
        #[serde(alias = "itemCount")]
        item_count: i64,
    }
    for text in [r#"{"item_count": 3}"#, r#"{"itemCount": 3}"#] {
        let response = AgentResponse::from(Message::assistant(text));
        assert_eq!(response.parse::<Named>().unwrap().unwrap().item_count, 3);
    }
}

#[test]
fn test_agent_response_value_raises_original_error_for_invalid_output() {
    #[derive(Debug, Deserialize)]
    struct Count {
        #[serde(rename = "count")]
        _count: i64,
    }
    let response = AgentResponse::from(Message::assistant(r#"{"count": "x"}"#));
    let error = response.parse::<Count>().unwrap_err();
    let original = error.downcast_ref::<serde_json::Error>().unwrap();
    assert!(original.to_string().contains("expected i64"), "{original}");
}

#[test]
fn test_agent_response_value_keeps_provider_value_for_defaulted_aliased_field() {
    #[derive(Deserialize)]
    struct Defaulted {
        #[serde(default, rename = "itemCount")]
        item_count: i64,
    }
    let response = AgentResponse::from(Message::assistant(r#"{"itemCount": 3}"#));
    assert_eq!(
        response.parse::<Defaulted>().unwrap().unwrap().item_count,
        3
    );
}
