//! .NET: `PortableValueTests.cs`.

use agent_framework_core::types::Message;
use agent_framework_workflows::DataValue;

#[test]
fn portable_value_delayed_value_remains_available_after_incompatible_request() {
    let text = serde_json::to_string(&DataValue::new(Message::assistant("Ready"))).unwrap();
    let value: DataValue = serde_json::from_str(&text).unwrap();
    assert_eq!(value.get::<String>(), None);
    assert_eq!(value.get::<Message>().unwrap().text(), "Ready");
    assert_eq!(value.get::<i64>(), None);
    assert_eq!(value.get::<Message>().unwrap().text(), "Ready");
}
