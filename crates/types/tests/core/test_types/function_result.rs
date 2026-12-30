//! Function results, and the difference between a content and JSON of a tool.

use agent_framework_types::{
    Annotation, Content, ContentKind, FunctionResult, Message, Role, ToolOutput,
};
use serde_json::{Value, json};

use super::{read, reread};

fn result(content: &Content) -> &FunctionResult {
    content.as_function_result().unwrap()
}

fn items(content: &Content) -> &[Content] {
    result(content).items.as_deref().unwrap()
}

fn types(content: &Content) -> Vec<&str> {
    items(content).iter().map(Content::type_name).collect()
}

#[test]
fn test_function_result_content() {
    let content = Content::function_result("1", json!({"param1": "value1"}));
    assert_eq!(content.type_name(), "function_result");
    assert!(result(&content).text().contains("param1"));
    assert!(result(&content).text().contains("value1"));
    assert_eq!(types(&content), ["text"]);
}

#[test]
fn test_function_result_occurrence_identity_and_status_roundtrip() {
    let content = Content::from(FunctionResult {
        id: Some("occurrence".into()),
        status: Some("completed".into()),
        ..FunctionResult::new("provider-call", vec![Content::text("done")])
    });
    let restored = reread(&content);
    assert_eq!(result(&restored).call_id, "provider-call");
    assert_eq!(result(&restored).id.as_deref(), Some("occurrence"));
    assert_eq!(result(&restored).status.as_deref(), Some("completed"));
}

#[test]
fn test_from_function_result_with_content_list() {
    let parts = vec![
        Content::text("Chart rendered."),
        Content::data(b"image_bytes", "image/png"),
    ];
    let content = Content::function_result("test-123", parts);
    assert_eq!(content.type_name(), "function_result");
    assert_eq!(result(&content).call_id, "test-123");
    assert_eq!(result(&content).text(), "Chart rendered.");
    assert_eq!(types(&content), ["text", "data"]);
    assert_eq!(items(&content)[0].as_text(), Some("Chart rendered."));
    assert_eq!(items(&content)[1].media_type(), Some("image/png"));
}

#[test]
fn test_from_function_result_with_string() {
    let content = Content::function_result("test-123", "just text");
    assert_eq!(content.type_name(), "function_result");
    assert_eq!(result(&content).call_id, "test-123");
    assert_eq!(result(&content).text(), "just text");
    assert_eq!(types(&content), ["text"]);
    assert_eq!(items(&content)[0].as_text(), Some("just text"));
}

fn text_and_image() -> Content {
    let parts = vec![
        Content::text("done"),
        Content::data(b"png_data", "image/png"),
    ];
    Content::function_result("call-1", parts)
}

#[test]
fn test_content_from_function_result_items_in_to_dict() {
    let data = serde_json::to_value(text_and_image()).unwrap();
    assert_eq!(data["items"].as_array().unwrap().len(), 2);
    assert_eq!(data["items"][0]["type"], "text");
    assert_eq!(data["items"][1]["type"], "data");
}

#[test]
fn test_from_function_result_with_only_rich_content_list() {
    let image = Content::data(b"image_bytes", "image/png");
    let content = Content::function_result("test-456", vec![image]);
    assert_eq!(content.type_name(), "function_result");
    assert_eq!(result(&content).result, Some(json!("")));
    assert_eq!(types(&content), ["data"]);
}

#[test]
fn test_function_result_items_roundtrip_via_dict() {
    let restored = reread(&text_and_image());
    assert_eq!(types(&restored), ["text", "data"]);
    assert_eq!(items(&restored)[0].as_text(), Some("done"));
}

#[test]
fn test_tool_result_nested_content_roundtrips() {
    let image = Content::uri("data:image/png;base64,iVBORw0KGgo=", None).unwrap();
    let citation = Annotation::citation().with("url", "https://example.com/source");
    let output = vec![
        Content::text("42").with_annotation(citation),
        Content::uri("https://example.com/report.pdf", Some("application/pdf")).unwrap(),
        Content::hosted_file("file_1"),
        Content::function_result("call_1", vec![Content::text("done")]),
    ];
    let contents = vec![
        Content::image_generation_result("ig_1", image.clone()),
        Content::mcp_result("mcp_1", output.clone()),
    ];
    let with_nulls: Vec<Value> = contents
        .iter()
        .map(|content| Value::Object(content.to_json_with_nulls()))
        .collect();
    let message = Message::new(Role::ASSISTANT, contents);

    let written = serde_json::to_value(&message).unwrap();
    let text = serde_json::to_string(&message).unwrap();
    for restored in [
        serde_json::from_value::<Message>(written).unwrap(),
        serde_json::from_value(json!({"role": "assistant", "contents": with_nulls})).unwrap(),
        serde_json::from_str(&text).unwrap(),
    ] {
        let [first, second] = restored.contents.as_slice() else {
            panic!("{restored:?}")
        };
        assert_eq!(image_output(first), &ToolOutput::from(image.clone()));
        assert_eq!(mcp_output(second), &ToolOutput::from(output.clone()));
    }
}

fn image_output(content: &Content) -> &ToolOutput {
    let ContentKind::ImageGenerationResult(body) = &content.kind else {
        panic!("{content:?}")
    };
    body.outputs.as_ref().unwrap()
}

fn mcp_output(content: &Content) -> &ToolOutput {
    let ContentKind::McpResult(body) = &content.kind else {
        panic!("{content:?}")
    };
    body.output.as_ref().unwrap()
}

#[test]
fn test_tool_result_json_with_content_type_name_roundtrips() {
    for tool_json in [
        json!({"type": "text", "value": 1}),
        json!({"type": "text", "text": "x"}),
        json!({"type": "data", "data": "AAAA", "media_type": "image/png"}),
        json!({"type": "text", "text": "x", "annotations": {"audience": ["user"]}}),
        json!({"type": "text", "function_call": {"a": 1}}),
    ] {
        let output = ToolOutput::List(vec![Content::text("42").into(), tool_json.clone().into()]);
        let mcp = reread(&Content::mcp_result("mcp_1", output.clone()));
        let image = reread(&Content::image_generation_result("ig_1", tool_json.clone()));

        assert_eq!(mcp_output(&mcp), &output);
        assert_eq!(image_output(&image), &ToolOutput::Json(tool_json.clone()));
        assert_eq!(mcp.to_json()["output"][1], tool_json);
        assert_eq!(image.to_json()["outputs"], tool_json);
    }
}

#[test]
fn test_tool_result_plain_outputs_roundtrip_via_dict() {
    let output = json!(["plain", {"type": "object", "value": 1}, {"type": ["x"]}, {"answer": 42}]);
    let mcp = reread(&Content::mcp_result("mcp_1", output.clone()));
    let ToolOutput::List(items) = mcp_output(&mcp) else {
        panic!("{mcp:?}")
    };
    assert!(
        items.iter().all(|item| matches!(item, ToolOutput::Json(_))),
        "{items:?}"
    );
    assert_eq!(mcp.to_json()["output"], output);
    assert_eq!(mcp_output(&mcp), &ToolOutput::from(output));

    let outputs = json!({"url": "https://example.com/a.png"});
    let image = reread(&Content::image_generation_result("ig_1", outputs.clone()));
    assert_eq!(image_output(&image), &ToolOutput::Json(outputs));
}

/// Python writes the list as `['hello', 'world']`. Here the model gets JSON, as it does for an object.
#[test]
fn test_from_function_result_with_non_content_list() {
    let content = Content::function_result("test-789", json!(["hello", "world"]));
    assert_eq!(content.type_name(), "function_result");
    assert_eq!(result(&content).text(), r#"["hello", "world"]"#);
    assert_eq!(types(&content), ["text"]);

    let saved = read(json!({"type": "function_result", "call_id": "c", "result": ["a"]}));
    assert_eq!(result(&saved).result, Some(json!(["a"])));
}
