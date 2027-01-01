//! Tools and schemas in the form of the service.

use agent_framework_core::types::{Content, ErrorKind, Message, Role};
use agent_framework_core::{ChatClient as _, ChatOptions, ResponseFormat, Tool};
use serde_json::{Value, json};

use crate::requests::{body_of, open, prepare, write, written_tool, written_tools};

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

/// Two open calls with one id of the provider. Only the framework id says which result is which.
fn same_id_twice(call_id: &str) -> Vec<Message> {
    let call = |own: &str, city: &str| {
        let arguments = json!({"city": city}).to_string();
        let mut call = Content::function_call(call_id, "weather", arguments);
        call.as_function_call_mut().unwrap().id = Some(own.to_owned());
        call
    };
    let result = |own: &str, text: &str| {
        let mut result = Content::function_result(call_id, text);
        result.as_function_result_mut().unwrap().id = Some(own.to_owned());
        Message::tool(vec![result])
    };
    let calls = Message::new(Role::ASSISTANT, vec![call("A", "Rome"), call("B", "Bern")]);
    vec![
        Message::user("?"),
        calls,
        result("B", "rain"),
        result("A", "sun"),
    ]
}

#[test]
fn a_result_goes_out_with_the_id_of_its_own_call() {
    let sent = write(&same_id_twice("toolu_1")).unwrap();
    let calls = &sent[1]["content"];
    assert_eq!(calls[0]["id"], "toolu_1");
    assert_ne!(calls[1]["id"], "toolu_1");
    let result = |place: usize| &sent[place]["content"][0];
    assert_eq!(
        result(2)["content"],
        json!([{"type": "text", "text": "rain"}])
    );
    assert_eq!(result(2)["tool_use_id"], calls[1]["id"]);
    assert_eq!(result(3)["tool_use_id"], calls[0]["id"]);
}

/// A rule for other fields sees only the fields beside it, so next to a reference it would forbid all of them.
#[test]
fn a_reference_at_the_root_is_written_out() {
    let person = json!({
        "type": "object", "title": "Person", "properties": {"friend": {"$ref": "#/$defs/Person"}},
    });
    let schema = json!({"$ref": "#/$defs/Person", "title": "Root", "$defs": {"Person": person}});
    let sent = body_of(formatted(schema));
    let schema = &sent["output_config"]["format"]["schema"];
    assert_eq!(schema.get("$ref"), None);
    assert_eq!(schema["title"], "Root");
    assert_eq!(schema["additionalProperties"], false);
    assert_eq!(schema["properties"]["friend"]["$ref"], "#/$defs/Person");
    assert_eq!(schema["$defs"]["Person"]["additionalProperties"], false);
    for wrong in [
        json!({"$ref": "#/$defs/Other", "$defs": {}}),
        json!({"$ref": "https://schemas.example/person"}),
        json!({"$ref": "#/$defs/A", "$defs": {"A": {"$ref": "#/$defs/A"}}}),
        json!({"$ref": "#/$defs/A", "required": ["x"], "$defs": {"A": {"type": "object"}}}),
    ] {
        let error = prepare(vec![Message::user("hi")], formatted(wrong.clone())).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest, "{wrong}");
    }
}
