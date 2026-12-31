//! The model gets only the tools that the program allows, because the service has no field for a list of them.

use agent_framework_core::types::{Content, ErrorKind, Message};
use agent_framework_core::{ChatOptions, ChatRequest, Tool, ToolChoice};
use serde_json::json;

use crate::service::{assistant, client, fields, map, tool_result, with};

fn options(choice: ToolChoice) -> ChatOptions {
    let function = |name| Tool::declaration(name, "", json!({"type": "object"}));
    let own = json!({"systemTool": {"name": "nova_grounding"}});
    ChatOptions {
        tools: vec![
            function("read"),
            function("delete"),
            Tool::service(map(own)),
        ],
        tool_choice: Some(choice),
        ..ChatOptions::default()
    }
}

#[test]
fn the_model_gets_only_the_allowed_tools() {
    let read = json!({"toolSpec": {"name": "read", "inputSchema": {"json": {"type": "object"}}}});
    let grounding = json!({"systemTool": {"name": "nova_grounding"}});
    for (choice, allowed, tools, written) in [
        (ToolChoice::AUTO, "read", &read, json!({"auto": {}})),
        (ToolChoice::REQUIRED, "read", &read, json!({"any": {}})),
        (
            ToolChoice::function("read"),
            "read",
            &read,
            json!({"tool": {"name": "read"}}),
        ),
        (
            ToolChoice::AUTO,
            "nova_grounding",
            &grounding,
            json!({"auto": {}}),
        ),
    ] {
        let sent = fields(&with(options(choice.only([allowed]).unwrap())));
        let expected = json!({"tools": [tools], "toolChoice": written});
        assert_eq!(sent["toolConfig"], expected);
    }
}

/// The service has no choice "none", so the request has no tool, and the calls of the history go out as text.
#[test]
fn an_empty_list_closes_all_tools() {
    let messages = || {
        vec![
            Message::user("Delete it."),
            assistant(vec![Content::function_call("c1", "delete", "{}")]),
            tool_result("c1", "done"),
        ]
    };
    for allowed in [&[][..], &["unknown"]] {
        let only = |choice: ToolChoice| choice.only(allowed.iter().copied()).unwrap();
        let sent = fields(&ChatRequest::new(
            messages(),
            options(only(ToolChoice::AUTO)),
        ));
        assert_eq!(sent.get("toolConfig"), None);
        let text = sent["messages"].to_string();
        assert!(!text.contains("toolUse"), "{text}");
        assert!(text.contains("Call of the tool delete"), "{text}");
        let error = client().prepare(&with(options(only(ToolChoice::REQUIRED))));
        assert_eq!(error.unwrap_err().kind(), ErrorKind::InvalidValue);
    }
}
