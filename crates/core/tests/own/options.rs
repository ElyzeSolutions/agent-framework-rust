//! Limits of the options that no test of Python covers.

use agent_framework_core::embedding::{EmbeddingClientInfo, EmbeddingOptions};
use agent_framework_core::types::{ErrorKind, JsonMap};
use agent_framework_core::{
    ArgumentError, ChatOptions, Instructions, JsonSchemaFormat, Tool, ToolChoice, ToolError, Values,
};
use serde_json::json;

/// Python reads all of these in the same way, besides the function that is not one of the allowed tools.
#[test]
fn a_tool_choice_can_name_no_function() {
    let read = |json| ToolChoice::from_json(&json);
    let any = read(json!({"mode": "required", "required_function_name": null}));
    assert_eq!(any.unwrap(), Some(ToolChoice::REQUIRED));
    let both =
        json!({"mode": "required", "required_function_name": "f", "allowed_tools": ["g", "f"]});
    assert_eq!(read(both.clone()).unwrap().unwrap().to_json(), both);
    for wrong in [
        json!({"mode": "auto", "required_function_name": null}),
        json!({"mode": "auto", "allowed_tools": null}),
        json!({"mode": "required", "required_function_name": "f", "allowed_tools": ["g"]}),
        json!({"mode": "required", "required_function_name": "f", "allowed_tools": []}),
        json!({"mode": null}),
        json!({}),
        json!([]),
        json!(""),
        json!("AUTO"),
    ] {
        assert!(read(wrong.clone()).is_err(), "{wrong}");
    }
}

/// "Exactly `f`" and "only `g`" exclude each other, so nobody can make such a choice.
#[test]
fn a_tool_choice_cannot_contradict_itself() {
    let f = ToolChoice::function("f");
    assert_eq!(
        f.clone().only(["g", "f"]).unwrap().function_name(),
        Some("f")
    );
    for wrong in [
        f.clone().only(["g"]),
        f.only([""; 0]),
        ToolChoice::NONE.only(["f"]),
        ToolChoice::NONE.only([""; 0]),
    ] {
        assert_eq!(wrong.unwrap_err().kind(), ErrorKind::Content);
    }
}

/// The model must call a tool one time only. What it may not use, it may not use later either.
#[test]
fn the_list_of_a_choice_stays_after_the_call() {
    let only = |choice: ToolChoice| choice.only(["f", "g"]).unwrap();
    for (before, after) in [
        (ToolChoice::AUTO, Some(ToolChoice::AUTO)),
        (ToolChoice::NONE, Some(ToolChoice::NONE)),
        (ToolChoice::REQUIRED, None),
        (ToolChoice::function("f"), None),
        (only(ToolChoice::AUTO), Some(only(ToolChoice::AUTO))),
        (only(ToolChoice::REQUIRED), Some(only(ToolChoice::AUTO))),
        (
            only(ToolChoice::function("f")),
            Some(only(ToolChoice::AUTO)),
        ),
    ] {
        assert_eq!(before.after_call(), after);
    }
}

/// A service gives its own tools other names than a function has.
#[test]
fn a_list_finds_the_tools_of_a_service() {
    let names = ["f", "raw", "web_search", "docs", "googleSearch", "spec"];
    let options = ChatOptions {
        tool_choice: Some(ToolChoice::REQUIRED.only(names).unwrap()),
        ..ChatOptions::default()
    };
    let allowed = options.allowed_tools();
    let service = |json: serde_json::Value| Tool::service(json.as_object().unwrap().clone());
    let function = |name: &str| Tool::declaration(name, "", json!({}));
    for (tool, expected) in [
        (function("f"), true),
        (function("other"), false),
        (
            service(json!({"type": "function", "function": {"name": "raw"}})),
            true,
        ),
        (
            service(json!({"type": "function", "function": {"name": "x"}})),
            false,
        ),
        (service(json!({"type": "custom", "name": "raw"})), true),
        (service(json!({"type": "web_search"})), true),
        (service(json!({"type": "web_search", "name": "x"})), false),
        (
            service(json!({"type": "mcp", "server_label": "docs"})),
            true,
        ),
        (service(json!({"type": "mcp", "server_label": "x"})), false),
        (service(json!({"googleSearch": {}})), true),
        (service(json!({"toolSpec": {"name": "spec"}})), true),
        (service(json!({"a": 1, "b": 2})), false),
    ] {
        assert_eq!(allowed.has(&tool), expected, "{tool:?}");
        assert!(ChatOptions::default().allowed_tools().has(&tool));
    }
    assert!(allowed.check(false).is_ok());
    assert_eq!(
        allowed.check(true).unwrap_err().kind(),
        ErrorKind::InvalidValue
    );
    assert!(ChatOptions::default().allowed_tools().check(true).is_ok());
}

/// A value that is set counts, also when it is zero or an empty list. An empty map says nothing.
#[test]
fn a_small_value_is_a_value() {
    let map = |key: &str| JsonMap::from_iter([(key.to_owned(), json!(1))]);
    let base = ChatOptions {
        stop: Some(vec!["a".to_owned()]),
        temperature: Some(0.5),
        store: Some(true),
        metadata: map("a"),
        extra: map("a"),
        instructions: Some("a".into()),
        ..ChatOptions::default()
    };
    let over = ChatOptions {
        stop: Some(Vec::new()),
        temperature: Some(0.0),
        store: Some(false),
        extra: map("b"),
        instructions: Some(" ".into()),
        ..ChatOptions::default()
    };
    let merged = base.merge(&over);
    assert_eq!(merged.stop, Some(Vec::new()));
    assert_eq!(merged.temperature, Some(0.0));
    assert_eq!(merged.store, Some(false));
    assert_eq!(merged.metadata, map("a"));
    assert_eq!(merged.extra.len(), 2);
    assert_eq!(merged.instructions, Some(Instructions::from("a\n ")));
    assert_eq!(base.extra, map("a"));
}

#[test]
fn a_number_that_is_no_number_is_refused() {
    let options = |temperature| ChatOptions {
        temperature: Some(temperature),
        ..ChatOptions::default()
    };
    for good in [0.0, -0.0, 2.0] {
        options(good).validate().unwrap();
    }
    for wrong in [f64::NAN, f64::INFINITY, -0.1, 2.1] {
        options(wrong).validate().unwrap_err();
    }
}

/// A program writes `Debug` into its log.
#[test]
fn debug_shows_the_names_of_open_values_and_not_the_values() {
    let secret = "private-value";
    let open = || {
        let json = json!({"extra_headers": {"authorization": secret}});
        json.as_object().unwrap().clone()
    };
    let options = ChatOptions {
        model: Some("model-1".to_owned()),
        extra: open(),
        additional_properties: open(),
        ..ChatOptions::default()
    };
    let values = Values::new().with_json("token", secret).with(5_u8);
    let wrong = ArgumentError::new("city", "is required", format!("'{secret}' is wrong"));
    let mut embedding = EmbeddingOptions::new();
    embedding.additional_properties = open();
    let service = EmbeddingClientInfo::new("test");
    let service = service.url(format!("https://me:{secret}@example.com/v1?key={secret}"));
    for (text, name) in [
        (format!("{options:?}"), "extra_headers"),
        (format!("{options:?}"), "model-1"),
        (format!("{values:?}"), "token"),
        (format!("{:?}", ToolError::from(wrong)), "is required"),
        (format!("{embedding:?}"), "extra_headers"),
        (format!("{service:?}"), "example.com"),
    ] {
        assert!(text.contains(name), "{text}");
        assert!(!text.contains(secret), "{text}");
    }
}

/// The schema goes one step down, and all that names a part of it must follow. A value that looks like a reference is none.
#[test]
fn references_follow_a_schema_into_its_object() {
    let strange = json!({"$ref": "#/items"});
    let schema = json!({
        "type": "array",
        "items": {"anyOf": [{"type": "string"}, {"$ref": "#"}, {"$ref": "#/$defs/part"}]},
        "minItems": 1,
        "contains": {"$ref": "#/items/anyOf/0"},
        "default": [strange],
        "$defs": {
            "part": {"type": "object", "properties": {
                "$ref": {"type": "string"},
                "kind": {"const": strange},
                "list": {"$ref": "#/items"},
                "other": {"$ref": "https://schemas.example/other"},
            }},
        },
    });
    let (format, is_packed) = JsonSchemaFormat::new("list", schema).in_object();
    assert!(is_packed);
    let schema = &format.schema;
    let at = |place: &str| schema.pointer(place).unwrap().clone();
    assert_eq!(
        at("/properties/data/items/anyOf/1/$ref"),
        "#/properties/data"
    );
    assert_eq!(at("/properties/data/items/anyOf/2/$ref"), "#/$defs/part");
    assert_eq!(
        at("/properties/data/contains/$ref"),
        "#/properties/data/items/anyOf/0"
    );
    assert_eq!(at("/properties/data/default/0"), strange);
    let part = "/$defs/part/properties";
    assert_eq!(at(&format!("{part}/$ref")), json!({"type": "string"}));
    assert_eq!(at(&format!("{part}/kind/const")), strange);
    assert_eq!(at(&format!("{part}/list/$ref")), "#/properties/data/items");
    assert_eq!(
        at(&format!("{part}/other/$ref")),
        "https://schemas.example/other"
    );
}
