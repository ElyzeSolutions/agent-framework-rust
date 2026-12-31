//! How a value of a program becomes JSON.

use std::collections::BTreeMap;

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, ChatResponse, ChatResponseUpdate, Content,
    ContinuationToken, JsonMap, MergeMode, Message, Role,
};
use agent_framework_workflows::{DataType, DataValue, WorkflowData};
use serde::ser::Error as _;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Value, json, to_value};

use super::{giving, text};
use crate::support::Caller;
use crate::support::flows::Ticket;

async fn output(value: DataValue) -> Value {
    let caller = Caller::local(giving(vec![value]));
    let outputs = caller.send(&text(false)).await.outputs();
    assert_eq!(outputs.len(), 1);
    outputs[0].clone()
}

#[tokio::test]
async fn test_encodes_application_values() {
    let tickets = BTreeMap::from([(
        "tickets".to_owned(),
        vec![Ticket::new("T-1"), Ticket::new("T-2")],
    )]);
    let ticket = |id: &str| json!({"ticket_id": id, "question": "Help"});
    for (value, expected) in [
        (DataValue::json(Value::Null), Value::Null),
        (DataValue::new(true), json!(true)),
        (DataValue::new(3), json!(3)),
        (DataValue::new(0.25), json!(0.25)),
        (DataValue::new("ready".to_owned()), json!("ready")),
        (
            DataValue::list(vec![DataValue::new("one".to_owned()), DataValue::new(2)]),
            json!(["one", 2]),
        ),
        (DataValue::new(Ticket::new("T-1")), ticket("T-1")),
        (
            DataValue::new(tickets),
            json!({"tickets": [ticket("T-1"), ticket("T-2")]}),
        ),
    ] {
        assert_eq!(output(value).await, expected);
    }
}

#[tokio::test]
async fn test_preserves_framework_output_instead_of_flattening_to_text() {
    let content = Content::text("typed content");
    let message = Message::new(Role::ASSISTANT, vec![Content::text("typed message")]);
    let response = AgentResponse {
        messages: vec![message.clone()],
        ..AgentResponse::default()
    };
    for (value, expected) in [
        (DataValue::new(content.clone()), to_value(content).unwrap()),
        (DataValue::new(message.clone()), to_value(message).unwrap()),
        (
            DataValue::new(response.clone()),
            to_value(response).unwrap(),
        ),
    ] {
        assert!(expected.is_object());
        assert_eq!(output(value).await, expected);
    }
}

#[tokio::test]
async fn test_workflow_frames_preserve_text_merge_mode() {
    for (mode, name) in [
        (MergeMode::Append, "append"),
        (MergeMode::Replace, "replace"),
    ] {
        let contents = vec![Content::text("Hello").with_merge_mode(mode)];
        let agent = AgentResponseUpdate::new(contents.clone());
        let chat = to_value(ChatResponseUpdate::new(contents)).unwrap();
        for update in [DataValue::new(agent), DataValue::json(chat)] {
            let contents = output(update).await["contents"].clone();
            assert_eq!(contents[0]["text"], "Hello");
            assert_eq!(contents[0]["merge_mode"], name);
        }
    }
}

/// A value that cannot be written. Its error has a part of it.
#[derive(Clone, Deserialize)]
struct Broken;

impl Serialize for Broken {
    fn serialize<S: Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
        Err(S::Error::custom("private-token"))
    }
}

impl WorkflowData for Broken {
    fn data_type() -> DataType {
        DataType::named("broken")
    }
}

async fn assert_refused(value: DataValue) {
    let caller = Caller::local(giving(vec![value]));
    let reply = caller.send(&text(false)).await;
    let message = reply.assert_only(500, "invalid_workflow_output");
    assert!(message.contains("not JSON-serializable"), "{message}");
    assert!(!message.contains("private-token"), "{message}");
}

#[tokio::test]
async fn test_rejects_unsupported_values_without_stringifying_or_dropping_them() {
    assert_refused(DataValue::new(Broken)).await;
    assert_refused(DataValue::new(vec![Broken])).await;
    let nested = DataValue::list(vec![DataValue::new(1), DataValue::new(Broken)]);
    assert_refused(nested).await;
}

/// A map in Rust whose keys are lists.
#[derive(Clone, Serialize, Deserialize)]
struct Table(BTreeMap<Vec<u8>, String>);

impl WorkflowData for Table {
    fn data_type() -> DataType {
        DataType::named("table")
    }
}

#[tokio::test]
async fn test_rejects_non_string_mapping_keys_before_json_coercion_without_leaking_values() {
    let table = Table(BTreeMap::from([(vec![1], "private-token".to_owned())]));
    assert_refused(DataValue::new(table.clone())).await;
    assert_refused(DataValue::new(vec![table])).await;
}

#[tokio::test]
async fn test_does_not_expose_private_provider_continuation() {
    let token = || {
        let token = ("private".to_owned(), json!("provider-token"));
        Some(ContinuationToken(JsonMap::from_iter([token])))
    };
    let values = [
        to_value(AgentResponse {
            continuation_token: token(),
            ..AgentResponse::default()
        }),
        to_value(AgentResponseUpdate {
            continuation_token: token(),
            ..AgentResponseUpdate::default()
        }),
        to_value(ChatResponse {
            continuation_token: token(),
            ..ChatResponse::default()
        }),
        to_value(ChatResponseUpdate {
            continuation_token: token(),
            ..ChatResponseUpdate::default()
        }),
    ];
    for value in values.map(Result::unwrap) {
        assert!(value.to_string().contains("provider-token"));
        for value in [value.clone(), json!({"answers": [value]})] {
            let output = output(DataValue::json(value)).await.to_string();
            assert!(!output.contains("continuation_token"), "{output}");
            assert!(!output.contains("provider-token"), "{output}");
        }
    }
}
