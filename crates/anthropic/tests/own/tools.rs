//! Tools and schemas in the form of the service.

use agent_framework_core::types::{ErrorKind, Message};
use agent_framework_core::{ChatClient as _, ChatOptions, ResponseFormat, Tool};
use serde_json::{Value, json};

use crate::requests::{body_of, open, prepare, written_tool, written_tools};

fn tool(name: &str, schema: Value) -> Tool {
    Tool::declaration(name, "Finds it.", schema)
}

/// The model finds a hidden tool only with the search of the service.
#[test]
fn hidden_tools_come_with_one_search() {
    let schema = || json!({"type": "object"});
    let tools = written_tools(vec![
        tool("one", schema()).deferred(),
        tool("two", schema()).deferred(),
        tool("three", schema()),
    ]);
    let hidden: Vec<_> = tools.iter().map(|tool| &tool["defer_loading"]).collect();
    assert_eq!(
        hidden,
        [&json!(true), &json!(true), &Value::Null, &Value::Null]
    );
    assert_eq!(tools[3]["name"], "tool_search_tool_bm25");
    let own = json!({"type": "tool_search_tool_regex_20251119", "name": "tool_search_tool_regex"});
    let own = Tool::service(own.as_object().unwrap().clone());
    let tools = written_tools(vec![tool("one", schema()).deferred(), own]);
    assert_eq!(tools.len(), 2);
}

#[test]
fn a_tool_without_a_schema_takes_an_empty_object() {
    for schema in [json!({}), Value::Null] {
        let written = written_tool(tool("now", schema));
        assert_eq!(written["input_schema"], json!({"type": "object"}));
    }
}

fn formatted(schema: Value) -> ChatOptions {
    ChatOptions {
        response_format: Some(ResponseFormat::schema("answer", schema)),
        ..ChatOptions::default()
    }
}

#[test]
fn each_object_of_the_answer_is_closed() {
    let part = json!({"type": ["object", "null"], "properties": {"b": {"type": "string"}}});
    let sent = body_of(formatted(json!({
        "type": "object",
        "properties": {"list": {"type": "array", "items": part}, "one": {"anyOf": [part]}},
        "$defs": {"part": part},
    })));
    let schema = &sent["output_config"]["format"]["schema"];
    for place in [
        "",
        "/properties/list/items",
        "/properties/one/anyOf/0",
        "/$defs/part",
    ] {
        let object = schema.pointer(place).unwrap();
        assert_eq!(object["additionalProperties"], false, "{place}");
    }
}

/// The service refuses such a schema with an error that names no place.
#[test]
fn an_object_that_is_open_on_purpose_is_an_error() {
    let numbers = json!({"type": "object", "additionalProperties": {"type": "number"}});
    let options = formatted(json!({"type": "object", "properties": {"prices": numbers}}));
    let error = prepare(vec![Message::user("hi")], options).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    assert!(error.to_string().contains("'properties.prices'"), "{error}");
}

#[test]
fn an_option_of_a_wrong_type_is_an_error_before_the_request() {
    for extra in [
        json!({"tools": "all"}),
        json!({"tools": [1]}),
        json!({"response_format": 1}),
        json!({"response_format": {"type": "json_object"}}),
        json!({"extra_body": []}),
        json!({"extra_body": {"messages": 1}}),
        json!({"additional_beta_flags": "one"}),
        json!({"additional_beta_flags": [1]}),
    ] {
        let error = prepare(vec![Message::user("hi")], open(extra.clone())).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest, "{extra}");
    }
}

#[test]
fn the_client_offers_the_search_and_the_shell_of_the_service() {
    let client = crate::requests::client();
    let search = client.web_search_tool().unwrap();
    assert_eq!(search.to_json()["type"], "web_search_20250305");
    let run = agent_framework_testkit::tool("run", &["command"], |_| String::new());
    let shell = client.shell_tool(run).unwrap().unwrap();
    assert_eq!(written_tool(shell)["type"], "bash_20250124");
    let error = client.shell_tool(search).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
}
