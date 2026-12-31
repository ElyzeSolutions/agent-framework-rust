//! Tools that the model must search for, and tools under one name.
//!
//! In .NET the search tool lists the tools that it hides. Here each tool says it itself, and a group is at the place of its first tool.

use agent_framework_core::{Tool, ToolGroup};
use agent_framework_openai::request::{CodeInterpreter, HostedMcpServer, tool_search};
use serde_json::{Value, json};

use crate::requests::tools;

fn tool(name: &str) -> Tool {
    Tool::declaration(name, "", json!({"type": "object", "properties": {}}))
}

/// A hidden tool of the group `crm`.
fn crm(name: &str, description: &str) -> Tool {
    let group = ToolGroup::new("crm", description);
    tool(name).with_group(group).deferred()
}

/// A function as the service gets it.
fn sent(name: &str) -> Value {
    json!({
        "type": "function",
        "name": name,
        "description": "",
        "parameters": {"type": "object", "properties": {}, "additionalProperties": false},
        "strict": false,
    })
}

fn sent_hidden(name: &str) -> Value {
    let mut tool = sent(name);
    tool["defer_loading"] = true.into();
    tool
}

fn search() -> Value {
    json!({"type": "tool_search", "execution": "server"})
}

#[test]
fn tool_search_tool_searchable_functions_deferred_non_streaming() {
    let hidden = |name| tool(name).deferred();
    assert_eq!(
        tools(vec![tool_search(), hidden("weather"), hidden("forecast")]),
        [search(), sent_hidden("weather"), sent_hidden("forecast")]
    );
}

#[test]
fn tool_search_tool_mixed_deferred_and_non_deferred_functions_non_streaming() {
    assert_eq!(
        tools(vec![
            tool_search(),
            tool("weather").deferred(),
            tool("important")
        ]),
        [search(), sent_hidden("weather"), sent("important")]
    );
}

/// Without a description there is no field for it.
#[test]
fn tool_search_tool_namespace_grouping_non_streaming() {
    assert_eq!(
        tools(vec![
            tool_search(),
            crm("customer", ""),
            crm("orders", ""),
            tool("important"),
        ]),
        [
            search(),
            json!({
                "type": "namespace",
                "name": "crm",
                "tools": [sent_hidden("customer"), sent_hidden("orders")],
            }),
            sent("important"),
        ]
    );
}

#[test]
fn tool_search_tool_namespace_all_deferred_non_streaming() {
    let sent = tools(vec![tool_search(), crm("customer", ""), crm("orders", "")]);
    assert_eq!(sent.len(), 2);
    assert_eq!(
        sent[1]["tools"],
        json!([sent_hidden("customer"), sent_hidden("orders")])
    );
}

#[test]
fn tool_search_tool_multiple_namespaces_non_streaming() {
    let weather = tool("weather").with_group(ToolGroup::new("weather", ""));
    let sent = tools(vec![tool_search(), crm("customer", ""), weather.deferred()]);
    let names: Vec<_> = sent.iter().map(|tool| tool["name"].as_str()).collect();
    assert_eq!(names, [None, Some("crm"), Some("weather")]);
    assert_eq!(sent[1]["tools"], json!([sent_hidden("customer")]));
    assert_eq!(sent[2]["tools"], json!([sent_hidden("weather")]));
}

#[test]
fn tool_search_tool_same_namespace_merged_non_streaming() {
    let sent = tools(vec![
        crm("customer", ""),
        tool("important"),
        crm("orders", ""),
        tool_search(),
    ]);
    assert_eq!(sent.len(), 3);
    assert_eq!(
        sent[0]["tools"],
        json!([sent_hidden("customer"), sent_hidden("orders")])
    );
}

#[test]
fn tool_search_tool_mcp_tool_namespace_grouping_non_streaming() {
    let server = Tool::from(HostedMcpServer {
        name: "my-mcp-server".into(),
        url: "http://localhost:8000/".into(),
        ..HostedMcpServer::default()
    });
    let server = server.with_group(ToolGroup::new("remote", "")).deferred();
    assert_eq!(
        tools(vec![tool_search(), tool("local"), server]),
        [
            search(),
            sent("local"),
            json!({
                "type": "namespace",
                "name": "remote",
                "tools": [{
                    "type": "mcp",
                    "server_label": "my-mcp-server",
                    "server_url": "http://localhost:8000/",
                    "defer_loading": true,
                }],
            }),
        ]
    );
}

/// The service refuses the marks on this tool, so it stays as it is.
#[test]
fn tool_search_tool_non_deferrable_tool_stays_top_level_non_streaming() {
    let code = Tool::from(CodeInterpreter::default());
    let code = code.with_group(ToolGroup::new("sandbox", "")).deferred();
    assert_eq!(
        tools(vec![tool_search(), code, tool("local")]),
        [
            search(),
            json!({"type": "code_interpreter", "container": {"type": "auto"}}),
            sent("local"),
        ]
    );
}

fn description(first: &str, second: &str) -> Value {
    let sent = tools(vec![crm("customer", first), crm("orders", second)]);
    assert_eq!(sent[0]["tools"].as_array().unwrap().len(), 2);
    sent[0]["description"].clone()
}

#[test]
fn tool_search_tool_namespace_with_description_non_streaming() {
    let text = "Customer relationship management tools.";
    assert_eq!(description(text, text), text);
}

#[test]
fn tool_search_tool_namespace_description_alone_does_not_wrap_non_streaming() {
    let group = ToolGroup::new("", "should not appear");
    let weather = tool("weather").with_group(group).deferred();
    assert_eq!(
        tools(vec![tool_search(), weather, tool("important")]),
        [search(), sent_hidden("weather"), sent("important")]
    );
}

#[test]
fn tool_search_tool_namespace_with_description_first_wins_non_streaming() {
    assert_eq!(description("first", "second"), "first");
}

#[test]
fn tool_search_tool_namespace_description_first_non_empty_wins_non_streaming() {
    assert_eq!(description("", "second"), "second");
}
