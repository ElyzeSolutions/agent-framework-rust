//! The model gets only the tools that the program allows, because the service has no field for a list of them.

use agent_framework_anthropic::request::HostedMcpServer;
use agent_framework_core::types::{ErrorKind, Message};
use agent_framework_core::{ChatOptions, Tool, ToolChoice};
use serde_json::{Value, json};

use crate::requests::{body_of, list, map, prepare};

fn function(name: &str) -> Tool {
    Tool::declaration(name, "Finds it.", json!({"type": "object"}))
}

fn options(choice: ToolChoice) -> ChatOptions {
    let service = |json| Tool::service(map(json));
    ChatOptions {
        tools: vec![
            function("read"),
            function("delete"),
            service(json!({"type": "web_search_20250305", "name": "web_search"})),
            service(
                json!({"type": "mcp", "server_label": "docs", "server_url": "https://docs.test"}),
            ),
        ],
        tool_choice: Some(choice),
        extra: map(
            json!({"tools": [{"type": "custom", "name": "raw", "input_schema": {"type": "object"}}]}),
        ),
        ..ChatOptions::default()
    }
}

fn names(body: &Value, field: &str) -> Vec<String> {
    let tools = list(&body[field]);
    let names = tools.iter().map(|tool| tool["name"].as_str().unwrap());
    names.map(str::to_owned).collect()
}

#[test]
fn the_model_gets_only_the_allowed_tools() {
    for (allowed, tools, servers) in [
        (&["read"][..], &["read"][..], &[""; 0][..]),
        (&["web_search", "raw"], &["web_search", "raw"], &[]),
        (&["docs"], &[], &["docs"]),
    ] {
        for (choice, kind) in [(ToolChoice::AUTO, "auto"), (ToolChoice::REQUIRED, "any")] {
            let choice = choice.only(allowed.iter().copied()).unwrap();
            let body = body_of(options(choice));
            assert_eq!(names(&body, "tools"), tools);
            assert_eq!(names(&body, "mcp_servers"), servers);
            assert_eq!(body["tool_choice"], json!({"type": kind}));
        }
    }
    let named = ToolChoice::function("read").only(["read", "raw"]).unwrap();
    let body = body_of(options(named));
    assert_eq!(names(&body, "tools"), ["read", "raw"]);
    assert_eq!(body["tool_choice"], json!({"type": "tool", "name": "read"}));
}

/// The service refuses calls in the history of a request without tools. So all of them go out, and the model may call none.
#[test]
fn an_empty_list_closes_all_tools() {
    for allowed in [&[][..], &["unknown"]] {
        let only = |choice: ToolChoice| choice.only(allowed.iter().copied()).unwrap();
        let body = body_of(options(only(ToolChoice::AUTO)));
        assert_eq!(
            names(&body, "tools"),
            ["read", "delete", "web_search", "raw"]
        );
        assert_eq!(body["tool_choice"], json!({"type": "none"}));
        let messages = vec![Message::user("Hello")];
        let error = prepare(messages, options(only(ToolChoice::REQUIRED)));
        assert_eq!(error.unwrap_err().kind(), ErrorKind::InvalidValue);
        let nothing = ChatOptions {
            tool_choice: Some(only(ToolChoice::AUTO)),
            ..ChatOptions::default()
        };
        assert_eq!(body_of(nothing).get("tool_choice"), None);
    }
}

/// Nobody writes an empty list to allow all tools.
#[test]
fn an_empty_list_closes_the_tools_of_a_server() {
    let server = HostedMcpServer::new("docs", "https://docs.test");
    let body = body_of(ChatOptions {
        tools: vec![server.allowed_tools([""; 0]).into()],
        ..ChatOptions::default()
    });
    let sent = &body["mcp_servers"][0]["tool_configuration"];
    assert_eq!(*sent, json!({"allowed_tools": []}));
}

/// The search of the service is there for a hidden tool that the model may use, and for no other one.
#[test]
fn the_search_comes_only_for_an_allowed_hidden_tool() {
    let sent = |allowed: &str| {
        let body = body_of(ChatOptions {
            tools: vec![function("hidden").deferred(), function("read")],
            tool_choice: Some(ToolChoice::AUTO.only([allowed]).unwrap()),
            ..ChatOptions::default()
        });
        names(&body, "tools")
    };
    assert_eq!(sent("hidden"), ["hidden", "tool_search_tool_bm25"]);
    assert_eq!(sent("read"), ["read"]);
}
