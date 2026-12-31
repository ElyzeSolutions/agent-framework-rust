//! Tools that the service runs, as JSON of the program, in the list that a tool can change.

use agent_framework_core::{LiveTools, Tool};
use serde_json::{Value, json};

fn service(json: Value) -> Tool {
    let Value::Object(json) = json else {
        panic!("a tool is a JSON object")
    };
    Tool::service(json)
}

fn lookup() -> Tool {
    service(json!({"type": "function", "name": "lookup", "parameters": {"type": "object"}}))
}

#[test]
fn test_remove_flat_function_mapping_by_name() {
    let tools = LiveTools::new(vec![lookup()]);
    tools.remove(&["lookup"]);
    assert!(tools.snapshot().is_empty());
}

#[test]
fn test_add_rejects_duplicate_flat_function_mapping() {
    let first = lookup();
    let tools = LiveTools::new(vec![first.clone()]);
    let duplicate = service(json!({
        "type": "function",
        "name": "lookup",
        "parameters": {"type": "object", "properties": {"query": {"type": "string"}}},
    }));
    let error = tools.add(&[duplicate]).unwrap_err();
    assert!(error.to_string().contains("lookup"));
    let [left] = tools.snapshot().try_into().unwrap();
    assert!(left.is_same(&first));
}

#[test]
fn test_remove_name_preserves_non_function_builtin_mapping() {
    let builtin = service(json!({"type": "web_search_preview", "name": "lookup"}));
    let tools = LiveTools::new(vec![builtin.clone()]);
    tools.remove(&["lookup"]);
    let [left] = tools.snapshot().try_into().unwrap();
    assert!(left.is_same(&builtin));
}
