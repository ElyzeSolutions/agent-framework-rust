//! `test_types.py`: the value of a tool becomes contents.

use agent_framework_core::types::{Content, ToolOutput};
use agent_framework_core::{IntoToolOutput, Json};
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Clone, Serialize)]
struct WeatherResult {
    temperature: f64,
    condition: &'static str,
}

const fn weather(temperature: f64, condition: &'static str) -> WeatherResult {
    WeatherResult {
        temperature,
        condition,
    }
}

fn parse(value: impl IntoToolOutput) -> Vec<Content> {
    value.into_tool_output().unwrap()
}

/// The text of a result with one text part.
fn text(value: impl IntoToolOutput) -> String {
    let contents = parse(value);
    assert_eq!(contents.len(), 1);
    assert_eq!(contents[0].type_name(), "text");
    contents[0].as_text().unwrap().to_owned()
}

fn read(value: impl IntoToolOutput) -> Value {
    serde_json::from_str(&text(value)).unwrap()
}

#[test]
fn test_parse_result_pydantic_model() {
    assert_eq!(
        text(Json(weather(22.5, "sunny"))),
        r#"{"temperature": 22.5, "condition": "sunny"}"#
    );
}

#[test]
fn test_parse_result_pydantic_model_in_list() {
    let results = vec![weather(20.0, "cloudy"), weather(25.0, "sunny")];
    assert_eq!(
        text(Json(results)),
        r#"[{"temperature": 20.0, "condition": "cloudy"}, {"temperature": 25.0, "condition": "sunny"}]"#
    );
}

#[test]
fn test_parse_result_pydantic_model_in_tuple() {
    let model = weather(22.5, "sunny");
    let tuple = read(Json((model.clone(),)));
    assert_eq!(tuple, json!([{"temperature": 22.5, "condition": "sunny"}]));
    assert_eq!(tuple, read(Json([model])));
}

#[test]
fn test_parse_result_nested_tuple_of_pydantic_models() {
    #[derive(Serialize)]
    struct Models {
        models: (WeatherResult,),
    }
    let model = weather(18.0, "rainy");
    let expected = json!({"temperature": 18.0, "condition": "rainy"});
    assert_eq!(read(Json([(model.clone(),)])), json!([[expected]]));
    assert_eq!(
        read(Json(Models { models: (model,) })),
        json!({"models": [expected]})
    );
}

#[test]
fn test_parse_result_pydantic_model_in_dict() {
    let results = std::collections::BTreeMap::from([
        ("current", weather(22.0, "partly cloudy")),
        ("forecast", weather(24.0, "sunny")),
    ]);
    assert_eq!(
        read(Json(results)),
        json!({
            "current": {"temperature": 22.0, "condition": "partly cloudy"},
            "forecast": {"temperature": 24.0, "condition": "sunny"},
        })
    );
}

#[test]
fn test_parse_result_nested_pydantic_model() {
    #[derive(Serialize)]
    struct NestedModel {
        name: &'static str,
        weather: WeatherResult,
    }
    let result = NestedModel {
        name: "Seattle",
        weather: weather(18.0, "rainy"),
    };
    assert_eq!(
        text(Json(result)),
        r#"{"name": "Seattle", "weather": {"temperature": 18.0, "condition": "rainy"}}"#
    );
}

/// The serializer of a type decides its form.
#[test]
fn test_parse_result_pydantic_model_uses_json_mode() {
    #[derive(Serialize)]
    #[serde(rename_all = "lowercase")]
    enum Status {
        Open,
    }
    #[derive(Serialize)]
    struct Ticket {
        status: Status,
        #[serde(serialize_with = "iso")]
        created: [u32; 6],
    }
    fn iso<S: serde::Serializer>(moment: &[u32; 6], serializer: S) -> Result<S::Ok, S::Error> {
        let [year, month, day, hour, minute, second] = moment;
        serializer.collect_str(&format_args!(
            "{year}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}"
        ))
    }
    let ticket = Ticket {
        status: Status::Open,
        created: [2024, 1, 1, 12, 0, 0],
    };
    assert_eq!(
        read(Json(ticket)),
        json!({"status": "open", "created": "2024-01-01T12:00:00"})
    );
}

#[derive(Serialize)]
struct TextLike<T> {
    text: T,
}

#[test]
fn test_parse_result_text_content_single() {
    let result = [TextLike {
        text: "Hello from MCP tool!",
    }];
    assert_eq!(text(Json(result)), r#"[{"text": "Hello from MCP tool!"}]"#);
}

#[test]
fn test_parse_result_text_content_multiple() {
    let result = ["First result", "Second result"].map(|text| TextLike { text });
    assert_eq!(
        text(Json(result)),
        r#"[{"text": "First result"}, {"text": "Second result"}]"#
    );
}

#[test]
fn test_parse_result_text_content_with_non_string_text() {
    assert_eq!(
        text(Json([TextLike { text: 12345 }])),
        r#"[{"text": 12345}]"#
    );
}

#[test]
fn test_parse_result_none_returns_empty_string() {
    assert_eq!(text(()), "");
    assert_eq!(text(None::<String>), "");
    assert_eq!(text(Value::Null), "");
    assert_eq!(text(Json(None::<WeatherResult>)), "");
}

#[test]
fn test_parse_result_string_passthrough() {
    for string in ["hello world", r#"{"key": "value"}"#, "é \"quoted\"\n"] {
        assert_eq!(text(string), string);
        assert_eq!(text(string.to_owned()), string);
        assert_eq!(text(Value::from(string)), string);
        assert_eq!(text(Json(string)), string);
    }
}

#[test]
fn test_parse_result_content_object() {
    assert_eq!(parse(Content::text("hello")), [Content::text("hello")]);
}

#[test]
fn test_parse_result_list_of_content() {
    let contents = vec![Content::text("hello"), Content::text("world")];
    assert_eq!(parse(contents.clone()), contents);
}

fn image(bytes: &[u8]) -> Content {
    Content::data(bytes, "image/png")
}

#[test]
fn test_parse_result_single_image_content() {
    let result = parse(image(b"fake_png_bytes"));
    assert_eq!(result, [image(b"fake_png_bytes")]);
    assert_eq!(result[0].type_name(), "data");
    assert_eq!(result[0].to_json()["media_type"], "image/png");
}

#[test]
fn test_parse_result_single_text_content() {
    assert_eq!(text(Content::text("just text")), "just text");
}

#[test]
fn test_parse_result_mixed_content_list() {
    let contents = vec![Content::text("Chart rendered."), image(b"image_bytes")];
    let result = parse(contents.clone());
    assert_eq!(result, contents);
    assert_eq!(result[0].type_name(), "text");
    assert_eq!(result[1].type_name(), "data");
}

#[test]
fn test_parse_result_tuple_of_content_preserves_order_and_uri() {
    let chart = Content::uri("https://example.com/chart.png", Some("image/png")).unwrap();
    let chart = chart.with_property("width", 640);
    let result = parse(vec![Content::text("Analysis complete"), chart.clone()]);
    assert_eq!(result, [Content::text("Analysis complete"), chart]);
    let json = result[1].to_json();
    assert_eq!(json["uri"], "https://example.com/chart.png");
    assert_eq!(json["media_type"], "image/png");
}

#[test]
fn test_parse_result_tuple_preserves_content_and_serializes_other_values() {
    let mixed = ToolOutput::List(vec![
        Content::text("Analysis complete").into(),
        json!({"status": "ok"}).into(),
        "plain".into(),
        Value::Null.into(),
    ]);
    let expected = ["Analysis complete", r#"{"status": "ok"}"#, "plain", "null"];
    assert_eq!(parse(mixed), expected.map(Content::text));
}

#[test]
fn test_parse_result_empty_tuple_serializes_as_empty_list() {
    assert_eq!(text(Json([(); 0])), "[]");
    assert_eq!(text(json!([])), "[]");
    assert_eq!(text(Vec::<Content>::new()), "[]");
}
