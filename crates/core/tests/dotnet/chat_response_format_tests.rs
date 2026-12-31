//! `ChatResponseFormatTests.cs`, for the form of a Rust type.

use agent_framework_core::{JsonSchemaFormat, ResponseFormat};
use serde_json::json;

/// abcd
#[derive(schemars::JsonSchema)]
#[expect(dead_code, reason = "only its schema is of interest")]
struct SomeType {
    /// efg
    some_integer: i32,
    /// hijk
    some_string: Option<String>,
}

/// The description of the type is in its schema, as in Python.
#[test]
fn for_json_schema_complex_type_succeeds() {
    let ResponseFormat::JsonSchema(format) = ResponseFormat::of::<SomeType>() else {
        panic!("not a schema");
    };
    assert_eq!(format.name, "SomeType");
    let mut schema = (*format.schema).clone();
    schema.as_object_mut().unwrap().remove("title");
    let wanted = json!({
        "description": "abcd",
        "type": "object",
        "properties": {
            "some_integer": {"description": "efg", "type": "integer"},
            "some_string": {"description": "hijk", "type": ["string", "null"]},
        },
        "required": ["some_integer"],
    });
    assert_eq!(schema, wanted);

    // The program can choose both texts.
    let chosen = JsonSchemaFormat {
        name: "my_name".to_owned(),
        description: Some("My text.".to_owned()),
        ..format.clone()
    };
    assert_eq!(chosen.schema, format.schema);
    assert_eq!(
        (&*chosen.name, chosen.description.as_deref()),
        ("my_name", Some("My text."))
    );
}
