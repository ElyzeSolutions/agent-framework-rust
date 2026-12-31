//! The texts and the schemas for the model are the ones of Python.

use std::sync::Arc;

use agent_framework_core::{ContextProvider, Instructions, Turn};
use agent_framework_harness::files::MemoryFileStore;
use agent_framework_harness::{FileAccessProvider, FileMemoryProvider, ModeProvider, TodoProvider};
use serde_json::{Map, Value, json};

/// Removes what only the tool of Python for schemas adds: titles, defaults, names of classes and references to them.
fn plain(schema: &Value, root: &Value) -> Value {
    let Value::Object(fields) = schema else {
        return schema.clone();
    };
    if let Some(reference) = fields.get("$ref").and_then(Value::as_str) {
        let place = reference.trim_start_matches('#');
        return plain(root.pointer(place).unwrap(), root);
    }
    let mut result = Map::new();
    let is_object = fields.get("type") == Some(&json!("object"));
    for (key, value) in fields {
        let is_noise = matches!(&**key, "title" | "default" | "$defs");
        if is_noise || (is_object && key == "description") {
            continue;
        }
        let value = match &**key {
            "properties" => {
                let fields = value.as_object().unwrap().iter();
                fields
                    .map(|(name, value)| (name.clone(), plain(value, root)))
                    .collect()
            }
            "items" => plain(value, root),
            _ => value.clone(),
        };
        result.insert(key.clone(), value);
    }
    if let Some(Value::Array(kinds)) = result.remove("anyOf") {
        let types: Vec<_> = kinds.iter().map(|kind| kind["type"].clone()).collect();
        result.insert("type".to_owned(), json!(types));
    }
    if is_object {
        result.entry("required").or_insert(json!([]));
    }
    Value::Object(result)
}

async fn same(provider: &dyn ContextProvider, name: &str) {
    let reference: Value = serde_json::from_str(include_str!("reference.json")).unwrap();
    let reference = &reference[name];
    let mut turn = Turn::default();
    provider.before_run(&mut turn).await.unwrap();

    let Some(Instructions::Text(text)) = turn.instructions.first() else {
        panic!("There is no text.");
    };
    assert_eq!(json!([text]), reference["instructions"]);
    let expected = reference["tools"].as_array().unwrap();
    assert_eq!(turn.tools.len(), expected.len());
    for (tool, expected) in turn.tools.iter().zip(expected) {
        let spec = tool.spec();
        assert_eq!(spec.name, expected["name"]);
        let description = expected["description"].as_str().unwrap();
        assert_eq!(spec.description, description.trim_end());
        let schema = &expected["parameters"];
        assert_eq!(*spec.parameters, plain(schema, schema), "{}", spec.name);
        let needs_approval = expected["approval"] == "always_require";
        assert_eq!(spec.needs_approval, needs_approval, "{}", spec.name);
    }
    let messages = turn.context().iter().flat_map(|(_, list)| list);
    let messages: Vec<_> = messages.map(|message| json!(message.text())).collect();
    let expected = reference["messages"].as_array().unwrap().iter();
    let expected: Vec<_> = expected
        .map(|message| message["contents"][0]["text"].clone())
        .collect();
    assert_eq!(messages, expected);
    assert_eq!(json!(turn.session.state().unwrap()), reference["state"]);
}

#[tokio::test]
async fn the_todo_list_looks_the_same_to_a_model() {
    same(&TodoProvider::new(), "todo").await;
}

#[tokio::test]
async fn the_modes_look_the_same_to_a_model() {
    same(&ModeProvider::new(), "mode").await;
}

#[tokio::test]
async fn file_access_looks_the_same_to_a_model() {
    let store = Arc::new(MemoryFileStore::new());
    same(&FileAccessProvider::new(store), "file_access").await;
}

#[tokio::test]
async fn file_memory_looks_the_same_to_a_model() {
    let store = Arc::new(MemoryFileStore::new());
    same(&FileMemoryProvider::new(store), "file_memory").await;
}
