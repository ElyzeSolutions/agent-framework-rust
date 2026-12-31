//! `FunctionCallContentTests.cs`, for the arguments that a tool gets.

use std::collections::BTreeMap;

use agent_framework_core::types::JsonMap;
use agent_framework_core::{Json, Tool};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::support::call;

#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema)]
enum Day {
    Monday,
    Tuesday,
    Wednesday,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct Values {
    a: Vec<Day>,
    b: f64,
    c: [u8; 2],
    d: BTreeMap<String, String>,
}

#[tokio::test]
async fn ai_function_factory_json_element_values_values_deserialized() {
    let tool = Tool::new("values", "", async |values: Values| {
        assert!(matches!(
            values.a[..],
            [Day::Monday, Day::Tuesday, Day::Wednesday]
        ));
        assert_eq!(values.c, [7, 44]);
        assert_eq!(values.d["property2"], "43");
        assert_eq!(values.d.len(), 3);
        values.b
    });
    let arguments = json!({
        "a": ["Monday", "Tuesday", "Wednesday"],
        "b": 123.4,
        "c": [7, 44],
        "d": {"property1": "42", "property2": "43", "property3": "44"},
    });
    assert_eq!(call(&tool, arguments).await, "123.4");
}

#[tokio::test]
async fn typeless_ai_function_json_element_values_accepts_arguments() {
    let schema = json!({"type": "object"});
    let tool = Tool::with_schema("any", "", schema, async |arguments: JsonMap, _| {
        Json(arguments)
    });
    let arguments = json!({
        "a": "string",
        "b": 123.4,
        "c": true,
        "d": false,
        "e": ["Monday", "Tuesday", "Wednesday"],
        "f": null,
    });
    let text = call(&tool, arguments.clone()).await;
    assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), arguments);
}
