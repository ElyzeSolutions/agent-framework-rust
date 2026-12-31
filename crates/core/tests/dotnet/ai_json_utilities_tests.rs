//! `AIJsonUtilitiesTests.cs`, for the schema of a tool and what it means for a call.

use std::sync::Arc;

use agent_framework_core::types::Content;
use agent_framework_core::{Tool, join_tools, schema_of};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::support::{call, refusal};

/// The schema without the names of the types: a title says nothing to the model.
fn schema<T: schemars::JsonSchema>() -> Value {
    fn drop_titles(value: &mut Value) {
        match value {
            Value::Object(map) => {
                if map.get("title").is_some_and(Value::is_string) {
                    map.remove("title");
                }
                map.values_mut().for_each(drop_titles);
            }
            Value::Array(items) => items.iter_mut().for_each(drop_titles),
            _ => {}
        }
    }
    let mut schema = schema_of::<T>();
    drop_titles(&mut schema);
    schema
}

fn celsius() -> String {
    "celsius".to_owned()
}

#[test]
fn create_function_json_schema_optional_parameters() {
    #[derive(Deserialize, schemars::JsonSchema)]
    #[expect(dead_code, reason = "only its schema is of interest")]
    struct Place {
        /// The city to get the weather for
        city: String,
        /// The unit to calculate the current temperature to
        #[serde(default = "celsius")]
        unit: String,
    }
    let wanted = json!({
        "type": "object",
        "properties": {
            "city": {"description": "The city to get the weather for", "type": "string"},
            "unit": {
                "description": "The unit to calculate the current temperature to",
                "type": "string",
                "default": "celsius",
            },
        },
        "required": ["city"],
    });
    assert_eq!(schema::<Place>(), wanted);
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
enum MyEnum {
    A,
    B,
}

#[test]
fn create_json_schema_default_parameters_generates_expected_json_schema() {
    #[expect(
        clippy::unnecessary_wraps,
        reason = "serde wants the type of the field"
    )]
    fn value() -> Option<String> {
        Some("defaultValue".to_owned())
    }

    /// The type
    #[derive(Deserialize, schemars::JsonSchema)]
    #[expect(dead_code, reason = "only its schema is of interest")]
    struct MyType {
        /// The parameter
        key: i32,
        enum_value: MyEnum,
        #[serde(default = "value")]
        value: Option<String>,
    }
    let wanted = json!({
        "description": "The type",
        "type": "object",
        "properties": {
            "key": {"description": "The parameter", "type": "integer"},
            "enum_value": {"$ref": "#/$defs/MyEnum"},
            "value": {"type": ["string", "null"], "default": "defaultValue"},
        },
        "required": ["key", "enum_value"],
        "$defs": {"MyEnum": {"type": "string", "enum": ["A", "B"]}},
    });
    assert_eq!(schema::<MyType>(), wanted);
}

#[test]
fn create_json_schema_nullable_enum_includes_type_keyword() {
    #[derive(Deserialize, schemars::JsonSchema)]
    enum Described {
        /// The first
        A,
        /// The second
        B,
    }
    #[derive(Deserialize, schemars::JsonSchema)]
    #[expect(dead_code, reason = "only its schema is of interest")]
    struct Choice {
        plain: Option<MyEnum>,
        described: Option<Described>,
    }
    let schema = schema::<Choice>();
    let plain = json!({"anyOf": [{"$ref": "#/$defs/MyEnum"}, {"type": "null"}]});
    assert_eq!(schema["properties"]["plain"], plain);
    let definitions = &schema["$defs"];
    assert_eq!(
        definitions["MyEnum"],
        json!({"type": "string", "enum": ["A", "B"]})
    );
    // With a comment, each value has its own part. The type and the value are still there.
    let values = definitions["Described"]["oneOf"].as_array().unwrap();
    let values: Vec<_> = values
        .iter()
        .map(|part| (&part["type"], &part["const"], &part["description"]))
        .collect();
    let text = &json!("string");
    assert_eq!(
        values,
        [
            (text, &json!("A"), &json!("The first")),
            (text, &json!("B"), &json!("The second"))
        ]
    );
}

#[tokio::test]
async fn create_function_json_schema_treats_integral_types_as_integer_even_with_allow_reading_from_string()
 {
    #[derive(Deserialize, schemars::JsonSchema)]
    struct Numbers {
        a: i32,
        b: Option<i32>,
        c: i64,
        d: i16,
        e: f32,
        f: f64,
    }
    let schema = schema::<Numbers>();
    for (name, wanted) in [
        ("a", json!("integer")),
        ("b", json!(["integer", "null"])),
        ("c", json!("integer")),
        ("d", json!("integer")),
        ("e", json!("number")),
        ("f", json!("number")),
    ] {
        assert_eq!(schema["properties"][name]["type"], wanted, "{name}");
    }
    let tool = Tool::new("sum", "", async |numbers: Numbers| {
        let whole = numbers.c + i64::from(numbers.a) + i64::from(numbers.d);
        let whole = whole + i64::from(numbers.b.unwrap_or_default());
        assert_eq!((numbers.e, numbers.f), (5.0, 6.5));
        whole
    });
    let texts = json!({"a": "1", "b": "2", "c": "3", "d": "4", "e": "5", "f": "6.5"});
    assert_eq!(call(&tool, texts).await, "10");
}

#[tokio::test]
async fn create_function_json_schema_reads_parameter_data_annotation_attributes() {
    #[derive(Deserialize, schemars::JsonSchema)]
    struct Limited {
        #[schemars(range(min = 1, max = 10))]
        num: i32,
        #[schemars(length(min = 1, max = 5))]
        str: String,
        #[serde(default)]
        #[schemars(length(max = 2), inner(range(min = 0)))]
        list: Vec<i32>,
    }
    let schema = schema::<Limited>();
    let fields = &schema["properties"];
    assert_eq!(
        fields["num"],
        json!({"type": "integer", "minimum": 1, "maximum": 10})
    );
    assert_eq!(
        fields["str"],
        json!({"type": "string", "minLength": 1, "maxLength": 5})
    );
    let tool = Tool::new("limited", "", async |limited: Limited| {
        format!("{} {} {}", limited.num, limited.str, limited.list.len())
    });
    // Letters count, not bytes.
    let fits = json!({"num": 10, "str": "\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}", "list": [1, 2]});
    assert_eq!(
        call(&tool, fits).await,
        "10 \u{e9}\u{e9}\u{e9}\u{e9}\u{e9} 2"
    );
    for (arguments, path, rule) in [
        (json!({"num": 0, "str": "a"}), "num", "must be at least 1"),
        (
            json!({"num": "11", "str": "a"}),
            "num",
            "must be at most 10",
        ),
        (
            json!({"num": 1, "str": ""}),
            "str",
            "must have at least 1 characters",
        ),
        (
            json!({"num": 1, "str": "secret"}),
            "str",
            "must have at most 5 characters",
        ),
        (
            json!({"num": 1, "str": "a", "list": [1, 2, 3]}),
            "list",
            "must have at most 2 items",
        ),
        (
            json!({"num": 1, "str": "a", "list": [1, -1]}),
            "list[1]",
            "must be at least 0",
        ),
    ] {
        let found = refusal(&tool, arguments).await;
        assert_eq!((&*found.0, &*found.1), (path, rule));
        assert!(!found.2.contains("secret"), "{}", found.2);
    }
    assert_eq!(tool.call_count(), 1);
}

#[tokio::test]
async fn create_function_json_schema_required_attribute_marks_nested_property_as_required() {
    #[derive(Deserialize, schemars::JsonSchema)]
    struct Inner {
        required_value: i32,
        required_text: String,
        #[serde(default)]
        optional_value: i32,
        optional_text: Option<String>,
    }
    #[derive(Deserialize, schemars::JsonSchema)]
    struct Outer {
        input: Inner,
    }
    let schema = schema::<Outer>();
    let mut required = schema["$defs"]["Inner"]["required"]
        .as_array()
        .unwrap()
        .clone();
    required.sort_by_key(ToString::to_string);
    assert_eq!(required, ["required_text", "required_value"]);

    let tool = Tool::new("nested", "", async |outer: Outer| {
        let Inner {
            required_value,
            required_text,
            optional_value,
            optional_text,
        } = outer.input;
        format!("{required_value} {required_text} {optional_value} {optional_text:?}")
    });
    let full = json!({"input": {"required_value": 1, "required_text": "a"}});
    assert_eq!(call(&tool, full).await, "1 a 0 None");
    let (path, rule, _) = refusal(&tool, json!({"input": {"required_value": 1}})).await;
    assert_eq!((&*path, &*rule), ("input.required_text", "is required"));
    assert_eq!(tool.call_count(), 1);
}

#[derive(Deserialize, schemars::JsonSchema)]
#[expect(dead_code, reason = "only its schema is of interest")]
struct Open {
    any: Value,
    /// Any value, too.
    described: Value,
    list: Vec<Value>,
}

#[test]
fn transform_json_schema_convert_boolean_schemas() {
    let fields = &schema::<Open>()["properties"];
    assert_eq!(fields["any"], json!({}));
    assert_eq!(
        fields["described"],
        json!({"description": "Any value, too."})
    );
    // A schema that the program wrote stays as it is.
    let written = json!({"type": "object", "properties": {"x": true, "y": false}});
    let tool = Tool::declaration("written", "", written.clone());
    assert_eq!(*tool.spec().parameters, written);
}

#[test]
fn create_json_schema_trivial_array_generates_expected_json_schema() {
    let wanted = json!({"type": "array", "items": {}});
    assert_eq!(schema::<Vec<Value>>(), wanted);
    assert_eq!(schema::<Open>()["properties"]["list"], wanted);
}

#[test]
fn transform_json_schema_invalid_input_throws_argument_exception() {
    for wrong in [json!(42), json!([1, 2, 3]), json!("text"), json!(true)] {
        let tool = Tool::declaration("wrong", "", wrong);
        let good = Tool::declaration("good", "", json!({"type": "object"}));
        let mut list = Vec::new();
        let error = join_tools(&mut list, &[good, tool]).unwrap_err();
        assert!(error.to_string().contains("'wrong'"), "{error}");
        assert!(list.is_empty());
    }
}

#[test]
fn create_json_schema_incorporates_types_and_annotations_net() {
    #[derive(Deserialize, schemars::JsonSchema)]
    #[expect(dead_code, reason = "only its schema is of interest")]
    struct Types {
        #[schemars(length(min = 1, max = 3))]
        list: Option<Vec<String>>,
        #[schemars(extend("format" = "date-time"))]
        time: Option<String>,
        #[schemars(extend("format" = "uuid"))]
        id: String,
        #[schemars(regex(pattern = "^[A-Z]+$"))]
        code: String,
    }
    let wanted = json!({
        "list": {
            "type": ["array", "null"],
            "items": {"type": "string"},
            "minItems": 1,
            "maxItems": 3,
        },
        "time": {"type": ["string", "null"], "format": "date-time"},
        "id": {"type": "string", "format": "uuid"},
        "code": {"type": "string", "pattern": "^[A-Z]+$"},
    });
    assert_eq!(schema::<Types>()["properties"], wanted);
}

/// .NET names the type of a content `$type`. Python and Rust name it `type`, and they also write properties that are empty.
#[test]
fn default_options_serializes_ai_content_collection_as_object() {
    let list = vec![Content::text("hello")];
    let expected = json!([{"type": "text", "text": "hello", "additional_properties": {}}]);
    let shared: Arc<[Content]> = list.clone().into();
    let one: [Content; 1] = [Content::text("hello")];
    assert_eq!(serde_json::to_value(list.as_slice()).unwrap(), expected);
    assert_eq!(serde_json::to_value(shared.as_ref()).unwrap(), expected);
    assert_eq!(serde_json::to_value(&one).unwrap(), expected);
    assert_eq!(serde_json::to_value(&list).unwrap(), expected);
}
