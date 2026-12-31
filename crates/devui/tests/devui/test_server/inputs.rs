//! What becomes of the input of a workflow.

use agent_framework_core::types::{Message, Role};
use agent_framework_devui::entity::select_input_type;
use agent_framework_devui::input::read_typed;
use agent_framework_workflows::{Context, DataType, DataValue, Executor, WorkflowData};
use serde_json::{Value, json};

fn messages() -> DataType {
    Vec::<Message>::data_type()
}

/// Reads an input for a workflow that takes a list of messages.
fn read(input: &Value) -> Option<Vec<Message>> {
    let value: DataValue = read_typed(input, &messages(), None);
    assert!(!matches!(value.data_type(), DataType::Any));
    value.get::<Vec<Message>>()
}

/// The input is no list of messages, so it goes on as it came.
fn stays(input: &Value) {
    let value = read_typed(input, &messages(), None);
    assert_eq!(value.to_json().unwrap(), *input);
}

#[test]
fn test_extract_executor_message_types_prefers_input_types() {
    let build = Executor::builder("start");
    let build = build.on(|_: String, _: Context| async { Ok(()) });
    let build = build.on(|_: Value, _: Context| async { Ok(()) });
    let types = build.build().unwrap().input_types();
    assert_eq!(types, [String::data_type(), Value::data_type()]);
}

#[test]
fn test_select_primary_input_type_prefers_string_and_dict() {
    let (text, whole, broken) = (String::data_type(), i64::data_type(), f64::data_type());
    let record = DataType::Map(Box::new(String::data_type()));
    assert_eq!(
        select_input_type(&[record.clone(), text.clone()]),
        Some(text)
    );
    assert_eq!(
        select_input_type(std::slice::from_ref(&record)),
        Some(record)
    );
    assert_eq!(select_input_type(&[whole.clone(), broken]), Some(whole));
}

#[test]
fn test_select_primary_input_type_returns_list_message_for_declarative_entry() {
    let all = [
        DataType::Map(Box::new(DataType::Any)),
        String::data_type(),
        messages(),
    ];
    assert_eq!(select_input_type(&all), Some(messages()));
}

#[test]
fn test_select_primary_input_type_bare_message_unchanged() {
    let all = [
        DataType::Map(Box::new(DataType::Any)),
        String::data_type(),
        Message::data_type(),
    ];
    assert_eq!(select_input_type(&all), Some(Message::data_type()));
}

#[test]
fn test_parse_input_for_type_wraps_string_in_list_message() {
    let read = read(&json!("hello")).unwrap();
    assert_eq!(read, [Message::user("hello")]);
}

#[test]
fn test_parse_input_for_type_wraps_message_in_list() {
    let message = Message::user("hi");
    let read = read(&serde_json::to_value(&message).unwrap());
    assert_eq!(read, Some(vec![message]));
}

#[test]
fn test_parse_input_for_type_list_message_passthrough() {
    let messages = vec![Message::user("a"), Message::assistant("b")];
    let read = read(&serde_json::to_value(&messages).unwrap());
    assert_eq!(read, Some(messages));
}

#[test]
fn test_parse_input_for_type_list_of_dicts_converted_to_list_message() {
    let input = json!([
        { "role": "user", "content": "hello" },
        { "role": "assistant", "content": "hi there" },
    ]);
    let read = read(&input).unwrap();
    assert_eq!(
        read,
        [Message::user("hello"), Message::assistant("hi there")]
    );
}

#[test]
fn test_parse_input_for_type_native_framework_message_dict_converted() {
    let read = read(&json!({ "role": "user", "contents": ["hello world"] })).unwrap();
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].role, Role::USER);
    assert_eq!(read[0].text(), "hello world");
}

#[test]
fn test_parse_input_for_type_message_to_dict_roundtrip() {
    let input = json!({
        "type": "message",
        "role": "user",
        "contents": [{ "type": "text", "text": "ping" }],
        "additional_properties": {},
    });
    let read = read(&input).unwrap();
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].role, Role::USER);
    assert_eq!(read[0].text(), "ping");
}

#[test]
fn test_parse_input_for_type_structured_dict_with_extra_keys_not_converted() {
    stays(&json!({ "input": "hello", "customer_id": 42 }));
}

#[test]
fn test_parse_input_for_type_data_only_dict_not_converted() {
    stays(&json!({ "data": "blob" }));
}

#[test]
fn test_parse_input_for_type_arbitrary_type_discriminator_not_converted() {
    stays(&json!({ "type": "SomeType" }));
}
