//! `AIFunctionFactoryTest.cs`: tools of Rust functions.

use agent_framework_core::types::{Content, JsonMap};
use agent_framework_core::{Json, Tool, ToolContext, schema_of};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::support::{call, invoke, map, refusal};

#[tokio::test]
async fn ai_content_return_type_not_serialized_by_default() {
    fn data() -> Content {
        Content::data([1, 2, 3], "application/octet-stream")
    }
    let text = Tool::new("text", "", async |_: JsonMap| Content::text("text"));
    let bytes = Tool::new("bytes", "", async |_: JsonMap| data());
    let both = Tool::new("both", "", async |_: JsonMap| {
        vec![Content::text("text"), data()]
    });
    let maybe = Tool::new("maybe", "", async |_: JsonMap| Some(data()));
    for (tool, wanted) in [
        (text, vec![Content::text("text")]),
        (bytes, vec![data()]),
        (both, vec![Content::text("text"), data()]),
        (maybe, vec![data()]),
    ] {
        assert_eq!(invoke(&tool, json!({})).await.unwrap(), wanted);
    }
}

/// The program hides an argument from the model and still gives it in its own call.
#[tokio::test]
async fn ai_function_factory_options_supports_skipping_parameters() {
    #[derive(Deserialize)]
    struct Both {
        first: String,
        second: i32,
    }
    let schema = json!({
        "type": "object",
        "properties": {"second": {"type": "integer"}},
        "required": ["second"],
    });
    let tool = Tool::with_schema("both", "", schema, async |both: Both, _| {
        format!("{}{}", both.first, both.second)
    });
    assert!(!tool.to_function_json().to_string().contains("first"));
    let arguments = json!({"first": "test", "second": 42});
    assert_eq!(call(&tool, arguments).await, "test42");
}

#[derive(Deserialize, schemars::JsonSchema)]
#[expect(dead_code, reason = "only its schema is of interest")]
struct Nullable {
    /// The model must give a field with this mark, so its schema has no `null`.
    #[schemars(required)]
    text: Option<String>,
    #[schemars(required)]
    number: Option<i32>,
    text_with_default: Option<String>,
    #[serde(default)]
    number_with_default: Option<i32>,
}

/// In Rust an `Option` is a value that can be missing, as everywhere in serde. .NET and Python say it with a default.
#[test]
fn json_schema_nullable_reference_type_parameters_allow_null() {
    let schema = schema_of::<Nullable>();
    let fields = &schema["properties"];
    for (name, wanted) in [
        ("text", json!("string")),
        ("number", json!("integer")),
        ("text_with_default", json!(["string", "null"])),
        ("number_with_default", json!(["integer", "null"])),
    ] {
        assert_eq!(fields[name]["type"], wanted, "{name}");
    }
    assert_eq!(fields["number_with_default"]["default"], Value::Null);
    let mut required = schema["required"].as_array().unwrap().clone();
    required.sort_by_key(ToString::to_string);
    assert_eq!(required, ["number", "text"]);
}

#[tokio::test]
async fn marshal_result_used_for_void_returning_methods() {
    let nothing = Tool::new("nothing", "", async |_: JsonMap| ());
    assert_eq!(call(&nothing, json!({})).await, "");
    let parsed = nothing.with_result_parser(|value| {
        assert_eq!(value, Value::Null);
        "the parser ran"
    });
    assert_eq!(call(&parsed, json!({})).await, "the parser ran");
}

#[derive(Deserialize, schemars::JsonSchema)]
struct Query {
    #[serde(rename = "$select")]
    select: String,
    top: i32,
}

fn query() -> Tool {
    Tool::new("query", "", async |query: Query| {
        format!("{}{}", query.select, query.top)
    })
}

#[test]
fn parameters_ai_parameter_name_attribute_overrides_schema_property_name() {
    let tool = query();
    let schema = &tool.spec().parameters;
    let wanted = json!({"$select": {"type": "string"}, "top": {"type": "integer"}});
    assert_eq!(schema["properties"], wanted);
    let required = schema["required"].as_array().unwrap();
    assert!(required.len() == 2 && required.contains(&json!("$select")));
}

#[tokio::test]
async fn parameters_mapped_by_ai_parameter_name_attribute_async() {
    let tool = query();
    let arguments = json!({"$select": "Name", "top": 2});
    assert_eq!(call(&tool, arguments).await, "Name2");
    let (path, rule, _) = refusal(&tool, json!({"select": "Name", "top": 2})).await;
    assert_eq!((&*path, &*rule), ("$select", "is required"));
}

#[tokio::test]
async fn parameters_missing_required_parameters_fail_async() {
    #[derive(Deserialize, schemars::JsonSchema)]
    struct One<T> {
        #[serde(rename = "theParam")]
        other_name: T,
    }
    #[derive(Deserialize, schemars::JsonSchema)]
    struct Optional {
        #[schemars(required)]
        #[serde(rename = "theParam")]
        other_name: Option<i32>,
    }
    let tools = [
        Tool::new("t", "", async |one: One<String>| one.other_name),
        Tool::new("t", "", async |one: One<i32>| one.other_name),
        Tool::new("t", "", async |one: Optional| one.other_name),
    ];
    for tool in &tools {
        let (path, rule, detail) = refusal(tool, json!({})).await;
        assert_eq!((&*path, &*rule), ("theParam", "is required"));
        assert!(detail.contains("theParam"), "{detail}");
        assert_eq!(tool.call_count(), 0);
    }
    assert_eq!(call(&tools[2], json!({"theParam": null})).await, "");
}

/// Only a schema that asks for a number turns a text into one.
#[tokio::test]
async fn parameters_tolerates_invalid_json_string_parameters() {
    #[derive(Deserialize, schemars::JsonSchema)]
    struct Any {
        param: Value,
    }
    let tool = Tool::new("any", "", async |any: Any| Json(json!([any.param])));
    for text in [
        "",
        "                 \r\n",
        "I am a string!",
        "/* Code snippet */ int main(void) { return 0; }",
        "let rec Y F x = F (Y F) x",
        "+3",
        "3",
        "true",
    ] {
        let arguments = map(json!({"param": text}));
        let value = tool.invoke_raw(arguments, ToolContext::default()).await;
        assert_eq!(value.unwrap(), json!([text]));
    }
}

#[derive(Deserialize, schemars::JsonSchema)]
struct Update {
    update: String,
    #[serde(default)]
    mark_complete: bool,
}

#[tokio::test]
async fn parameters_unmapped_member_handling_default_ignores_extra_argument_async() {
    let tool = Tool::new("update", "", async |update: Update| {
        format!("{}:{}", update.update, update.mark_complete)
    });
    let arguments = json!({"update": "Done", "phase": "completed"});
    assert_eq!(call(&tool, arguments).await, "Done:false");
}

#[tokio::test]
async fn parameters_unmapped_member_handling_disallow_throws_on_extra_argument_async() {
    #[derive(Deserialize, schemars::JsonSchema)]
    #[serde(deny_unknown_fields)]
    struct Strict {
        task_id: String,
        update: String,
        #[serde(default)]
        mark_complete: bool,
    }
    let tool = Tool::new("update", "", async |strict: Strict| {
        format!(
            "{}:{}:{}",
            strict.task_id, strict.update, strict.mark_complete
        )
    });
    let mut arguments = json!({"task_id": "abc", "update": "Done", "phase": "completed"});
    let (_, rule, detail) = refusal(&tool, arguments.clone()).await;
    assert_eq!(rule, "is not a known name");
    assert!(detail.contains("phase"), "{detail}");
    assert_eq!(tool.call_count(), 0);
    arguments.as_object_mut().unwrap().remove("phase");
    assert_eq!(call(&tool, arguments).await, "abc:Done:false");
}

#[tokio::test]
async fn parameters_unmapped_member_handling_disallow_parameterless_method_throws_on_any_argument_async()
 {
    let schema = json!({"type": "object", "properties": {}, "additionalProperties": false});
    let tool = Tool::with_schema("ok", "", schema, async |_: JsonMap, _| "ok");
    assert_eq!(call(&tool, json!({})).await, "ok");
    let (_, _, detail) = refusal(&tool, json!({"phase": "completed"})).await;
    assert!(detail.contains("phase"), "{detail}");
}
