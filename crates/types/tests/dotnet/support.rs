//! Small parts for the tests.

use std::fmt::Debug;

use agent_framework_types::{Content, Raw};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, from_value, json, to_value};

/// The value is written as this JSON, and the JSON gives the same value.
#[track_caller]
pub fn is_saved<T: Serialize + DeserializeOwned + PartialEq + Debug>(value: &T, saved: &Value) {
    assert_eq!(&to_value(value).unwrap(), saved);
    assert_eq!(&from_value::<T>(saved.clone()).unwrap(), value);
}

/// The same for a content with a property and with an object of the provider, which is never written.
#[track_caller]
pub fn is_content(content: Content, mut saved: Value) {
    let mut content = content.with_property("key", "val");
    content.raw = Raw::new("of the provider");
    saved["additional_properties"] = json!({"key": "val"});
    is_saved(&content, &saved);
    let read: Content = from_value(saved).unwrap();
    assert!(read.raw.is_empty());
}

/// One call of each kind, with only the id where that is allowed.
pub fn calls() -> Vec<Content> {
    vec![
        Content::function_call("c1", "f", "{}"),
        Content::mcp_call("c2", "server", "f", "{}"),
        Content::code_interpreter_call("c3", Vec::new()),
        Content::image_generation_call("c4"),
        Content::search_call("c5", "web_search", "{}"),
        Content::shell_call("c6", vec!["ls".to_owned()]),
    ]
}

/// One result of each kind.
pub fn results() -> Vec<Content> {
    vec![
        Content::function_result("c1", "done"),
        Content::mcp_result("c2", "done"),
        Content::code_interpreter_result("c3", Vec::new()),
        Content::image_generation_result("c4", Vec::new()),
        Content::search_result("c5", "web_search", json!({})),
        Content::shell_result("c6", Vec::new()),
    ]
}

/// Each content comes back from JSON as its own kind, in a list and alone.
#[track_caller]
pub fn come_back(contents: &[Content]) {
    let saved = to_value(contents).unwrap();
    let read: Vec<Content> = from_value(saved).unwrap();
    assert_eq!(read, contents);
    for (read, content) in read.iter().zip(contents) {
        assert_eq!(read.type_name(), content.type_name());
        let alone: Content = from_value(to_value(content).unwrap()).unwrap();
        assert_eq!(&alone, content);
    }
}
