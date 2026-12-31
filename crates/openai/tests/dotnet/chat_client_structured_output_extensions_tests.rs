//! `ChatClientStructuredOutputExtensionsTests.cs`

use agent_framework_core::{ChatOptions, ResponseFormat};
use serde_json::json;

use crate::requests::body_of;

#[derive(schemars::JsonSchema)]
#[expect(dead_code, reason = "only its schema is of interest")]
struct Data<T> {
    value: Option<T>,
}

#[derive(schemars::JsonSchema)]
#[expect(dead_code, reason = "only its schema is of interest")]
struct Animal {
    id: i32,
}

/// The service refuses other characters, and long names.
#[test]
fn can_use_native_structured_output_with_sanitized_type_name() {
    let name = |format| {
        let body = body_of(ChatOptions {
            response_format: Some(format),
            ..ChatOptions::default()
        });
        body["text"]["format"]["name"].as_str().unwrap().to_owned()
    };
    let is_valid = |name: &str| {
        let allowed = |char: char| char.is_ascii_alphanumeric() || "_-".contains(char);
        (1..=64).contains(&name.len()) && name.chars().all(allowed)
    };
    let generic = name(ResponseFormat::of::<Data<Vec<Animal>>>());
    assert!(is_valid(&generic), "{generic}");
    assert!(generic.contains("Data"), "{generic}");
    let schema = || json!({"type": "object"});
    let written = name(ResponseFormat::schema("Data<Tier, \u{e4}>", schema()));
    assert_eq!(written, "Data_Tier____");
    assert!(is_valid(&name(ResponseFormat::schema(
        "a".repeat(100),
        schema()
    ))));
}
