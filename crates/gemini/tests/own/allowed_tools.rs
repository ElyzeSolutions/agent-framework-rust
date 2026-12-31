//! Which tools the model may use. The list of Google is only for functions, and an empty one means "all functions".

use agent_framework_core::types::ErrorKind;
use agent_framework_core::{ChatOptions, Tool, ToolChoice};
use serde_json::{Value, json};

use crate::service::{body, client, hello, map};

fn options(choice: ToolChoice) -> ChatOptions {
    let function = |name| Tool::declaration(name, "", Value::Null);
    ChatOptions {
        tools: vec![
            function("read"),
            function("delete"),
            Tool::service(map(json!({"googleSearch": {}}))),
        ],
        tool_choice: Some(choice),
        ..ChatOptions::default()
    }
}

#[test]
fn a_tool_of_google_goes_out_only_when_it_is_allowed() {
    let function = |name: &str| json!({"name": name, "description": ""});
    // All functions stay, because their list keeps the model from the others.
    let functions = json!({"functionDeclarations": [function("read"), function("delete")]});
    let only = |names: &[&str]| ToolChoice::AUTO.only(names.iter().copied()).unwrap();
    let sent = body(options(only(&["read"])));
    assert_eq!(sent["tools"], json!([functions]));
    let calling = json!({"mode": "VALIDATED", "allowedFunctionNames": ["read"]});
    assert_eq!(sent["toolConfig"]["functionCallingConfig"], calling);
    let sent = body(options(only(&["googleSearch"])));
    assert_eq!(sent["tools"], json!([functions, {"googleSearch": {}}]));
    assert_eq!(
        sent["toolConfig"]["functionCallingConfig"],
        json!({"mode": "NONE"})
    );
}

#[test]
fn an_empty_list_closes_all_functions() {
    for names in [&[][..], &["unknown"]] {
        let only = |choice: ToolChoice| choice.only(names.iter().copied()).unwrap();
        let sent = body(options(only(ToolChoice::AUTO)));
        assert_eq!(
            sent["toolConfig"]["functionCallingConfig"],
            json!({"mode": "NONE"})
        );
        assert_eq!(sent["tools"].as_array().unwrap().len(), 1);
        let error = client().prepare(&hello(options(only(ToolChoice::REQUIRED))));
        assert_eq!(error.unwrap_err().kind(), ErrorKind::InvalidValue);
    }
}
