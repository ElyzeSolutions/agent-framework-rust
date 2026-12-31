//! Hidden tools, namespaces, and tools in the open options.

use agent_framework_core::types::ErrorKind;
use agent_framework_core::{ChatOptions, Tool, ToolGroup};
use agent_framework_openai::request::{HostedMcpServer, exact_arguments, local_shell};
use serde_json::{Value, json};

use crate::requests::{body_of, map, open, tools};

fn tool(name: &str) -> Tool {
    Tool::declaration(name, "", json!({"type": "object", "properties": {}}))
}

fn in_group(name: &str, description: &str) -> Tool {
    tool(name).with_group(ToolGroup::new("crm", description))
}

fn search() -> Value {
    json!({"type": "tool_search", "execution": "server"})
}

#[test]
fn a_hidden_tool_brings_the_search_for_tools() {
    let sent = tools(vec![tool("one").deferred(), tool("two")]);
    assert_eq!(sent.len(), 3);
    assert_eq!(sent[0]["defer_loading"], true);
    assert!(sent[1].get("defer_loading").is_none());
    assert_eq!(sent[2], search());
    let own = Tool::service(map(search()));
    assert_eq!(tools(vec![own, tool("one").deferred()]).len(), 2);
}

#[test]
fn tools_of_one_namespace_are_together_at_the_place_of_the_first() {
    let sent = tools(vec![
        in_group("one", "Customers."),
        tool("two"),
        in_group("three", "Customers.").deferred(),
    ]);
    assert_eq!(sent.len(), 3);
    assert_eq!(sent[0]["type"], "namespace");
    assert_eq!(sent[0]["name"], "crm");
    assert_eq!(sent[0]["description"], "Customers.");
    assert_eq!(sent[0]["tools"][0]["name"], "one");
    assert_eq!(sent[0]["tools"][1]["name"], "three");
    assert_eq!(sent[0]["tools"][1]["defer_loading"], true);
    assert_eq!(sent[1]["name"], "two");
    assert_eq!(sent[2], search());
}

#[test]
fn open_tools_come_after_the_typed_ones() {
    let mut options = open(json!({"tools": [{"type": "web_search"}], "tool_choice": "auto"}));
    options.tools = vec![tool("one")];
    let sent = body_of(options);
    assert_eq!(sent["tools"][0]["name"], "one");
    assert_eq!(sent["tools"][1]["type"], "web_search");
    assert_eq!(sent["tool_choice"], "auto");
}

/// The service refuses a choice between no tools.
#[test]
fn without_tools_there_is_no_field_about_them() {
    for tools in [Value::Null, json!([])] {
        let sent = body_of(ChatOptions {
            allow_multiple_tool_calls: Some(true),
            ..open(json!({"tools": tools, "tool_choice": "required"}))
        });
        for key in ["tools", "tool_choice", "parallel_tool_calls"] {
            assert!(sent.get(key).is_none(), "{key}");
        }
    }
}

#[test]
fn a_tool_without_code_is_no_local_shell() {
    let error = local_shell(tool("run")).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
}

#[test]
fn a_tool_without_a_schema_takes_no_arguments() {
    let sent = tools(vec![Tool::declaration("now", "", Value::Null)]);
    let expected = json!({"type": "object", "properties": {}, "additionalProperties": false});
    assert_eq!(sent[0]["parameters"], expected);
}

/// The service takes only one search for tools.
#[test]
fn a_search_in_the_open_tools_is_not_added_again() {
    let mut options = open(json!({"tools": [search()]}));
    options.tools = vec![tool("one").deferred()];
    let sent = body_of(options);
    assert_eq!(sent["tools"].as_array().unwrap().len(), 2);
    assert_eq!(sent["tools"][1], search());
}

/// The headers of a server can have a password.
#[test]
fn no_text_about_a_tool_has_a_secret() {
    for connector_id in [None, Some("connector".to_owned())] {
        let server = HostedMcpServer {
            name: "docs".into(),
            url: "https://x.test".into(),
            connector_id,
            headers: [("Authorization".to_owned(), "Bearer secret".to_owned())].into(),
            ..HostedMcpServer::default()
        };
        let texts = [format!("{server:?}"), format!("{:?}", Tool::from(server))];
        assert!(
            texts.iter().all(|text| !text.contains("secret")),
            "{texts:?}"
        );
    }
}

#[test]
fn exact_arguments_never_change_what_a_schema_means() {
    let of = |field: Value| json!({"type": "object", "properties": {"field": field}, "required": ["field"]});
    let closed = |mut schema: Value| {
        schema["additionalProperties"] = false.into();
        schema
    };
    let inner = json!({"type": "object", "properties": {"x": {"type": "null"}}, "required": ["x"]});
    let good = [
        (of(json!({"type": "string"})), of(json!({"type": "string"}))),
        (of(inner.clone()), of(closed(inner))),
        (
            of(json!({"type": "integer", "format": "uint32", "minimum": 0})),
            of(json!({"type": "integer", "minimum": 0})),
        ),
    ];
    for (schema, expected) in good {
        assert_eq!(exact_arguments(&schema), Some(closed(expected)));
    }
    let none = closed(json!({"type": "object", "properties": {}, "required": []}));
    assert_eq!(exact_arguments(&json!({"type": "object"})), Some(none));
    let optional = json!({"type": "object", "properties": {"field": {"type": "string"}}});
    let mut open = of(json!({"type": "string"}));
    open["additionalProperties"] = true.into();
    for schema in [
        optional.clone(),
        open,
        of(optional),
        of(json!(true)),
        of(json!({"description": "anything"})),
        of(json!({"type": "object"})),
        of(json!({"type": "string", "default": "x"})),
        of(json!({"type": "string", "not": {"const": "x"}})),
        json!(true),
    ] {
        assert_eq!(exact_arguments(&schema), None, "{schema}");
    }
}
