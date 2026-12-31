use agent_framework_core::types::ErrorKind;
use agent_framework_core::{ChatOptions, Tool, ToolChoice, ToolMode};
use serde_json::{Value, json};

use crate::service::{Server, ask, body, hello_world, open, test_answer, with_tools};

fn choosing(choice: Option<ToolChoice>) -> ChatOptions {
    ChatOptions {
        tool_choice: choice,
        ..with_tools(vec![hello_world()])
    }
}

#[test]
fn test_cmc_with_dict_tool_passthrough() {
    let own = json!({"type": "function", "function": {"name": "custom_tool", "parameters": {}}});
    let tool = Tool::service(own.as_object().unwrap().clone());
    let server = Server::whole(test_answer());
    ask(&server, with_tools(vec![tool])).unwrap();
    assert_eq!(server.bodies()[0]["tools"], json!([own]));
}

#[test]
fn test_prepare_options_single_stop_string_becomes_list() {
    let body = body(open(json!({"stop": "END"}))).unwrap();
    assert_eq!(body["options"]["stop"], json!(["END"]));
}

#[test]
fn test_prepare_options_tool_choice_none_omits_tools() {
    let body = body(choosing(Some(ToolChoice::NONE))).unwrap();
    assert_eq!((body.get("tools"), body.get("tool_choice")), (None, None));
}

#[test]
fn test_prepare_options_auto_tool_choice_keeps_tools() {
    for choice in [None, Some(ToolChoice::AUTO)] {
        let body = body(choosing(choice)).unwrap();
        let parameters = Value::clone(&hello_world().spec().parameters);
        let function = json!({"name": "hello_world", "description": "", "parameters": parameters});
        assert_eq!(
            body["tools"],
            json!([{"type": "function", "function": function}])
        );
        assert_eq!(body.get("tool_choice"), None);
    }
}

/// An unknown mode is no value in Rust. A choice whose fields exclude each other is the mistake that is left.
#[test]
fn test_prepare_options_invalid_tool_choice_raises() {
    let choice = ToolChoice {
        mode: ToolMode::Auto,
        ..ToolChoice::function("hello_world")
    };
    let error = body(choosing(Some(choice))).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Content);
}

#[test]
fn test_prepare_options_unsupported_tool_choice_raises() {
    for choice in [
        ToolChoice::REQUIRED,
        ToolChoice::function("hello_world"),
        ToolChoice::AUTO.only(["hello_world"]),
        ToolChoice::REQUIRED.only(["hello_world"]),
    ] {
        let error = body(choosing(Some(choice))).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    }
}
