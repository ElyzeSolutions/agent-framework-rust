//! Contents from the protocol and back, and the schemas of tools and prompts.

use agent_framework_core::Values;
use agent_framework_core::types::{Content, ContentKind, Message, OtherContent, Role};
use agent_framework_mcp::{Sampling, message_blocks};
use serde_json::{Value, json};

use super::tools;
use crate::support::fake::{FakeServer, tool_with};
use crate::support::model::FakeModel;

/// The message that the model gets for this block of the protocol.
async fn message(role: &str, block: &Value) -> Message {
    let model = FakeModel::text("ok");
    let fake = FakeServer::new();
    let sampling = Sampling::new(model.client()).approve_with(|_: &_| true);
    let server = fake.builder().sampling(sampling).build().unwrap();
    server.connect(&Values::new()).await.unwrap();
    let request = json!({"messages": [{"role": role, "content": block}], "maxTokens": 10});
    fake.sample(request).await.unwrap();
    let messages: Vec<_> = model.last().messages.visible().cloned().collect();
    assert_eq!(messages.len(), 1);
    messages[0].clone()
}

async fn content(block: &Value) -> Content {
    let mut message = message("user", block).await;
    assert_eq!(message.contents.len(), 1);
    let content = message.contents.remove(0);
    assert_eq!(content.raw.get::<Value>(), Some(block));
    content
}

/// The address and the type of a file.
#[track_caller]
fn media(content: &Content) -> (&str, &str, Option<&str>) {
    match &content.kind {
        ContentKind::Data(media) | ContentKind::Uri(media) => {
            (content.type_name(), &media.uri, media.media_type.as_deref())
        }
        other => panic!("not a file: {other:?}"),
    }
}

#[tokio::test]
async fn test_mcp_prompt_message_to_ai_content() {
    let block = json!({"type": "text", "text": "Hello, world!"});
    let message = message("user", &block).await;
    assert_eq!(message.role, Role::USER);
    assert_eq!(message.contents.len(), 1);
    assert_eq!(message.contents[0].as_text(), Some("Hello, world!"));
    assert_eq!(message.contents[0].raw.get::<Value>(), Some(&block));
}

#[tokio::test]
async fn test_mcp_content_types_to_ai_content_text() {
    let content = content(&json!({"type": "text", "text": "Sample text"})).await;
    assert_eq!(content.as_text(), Some("Sample text"));
}

#[tokio::test]
async fn test_mcp_content_types_to_ai_content_image() {
    let content =
        content(&json!({"type": "image", "data": "YWJj", "mimeType": "image/jpeg"})).await;
    let expected = ("data", "data:image/jpeg;base64,YWJj", Some("image/jpeg"));
    assert_eq!(media(&content), expected);
}

#[tokio::test]
async fn test_mcp_content_types_to_ai_content_audio() {
    let content = content(&json!({"type": "audio", "data": "ZGVm", "mimeType": "audio/wav"})).await;
    let expected = ("data", "data:audio/wav;base64,ZGVm", Some("audio/wav"));
    assert_eq!(media(&content), expected);
}

#[tokio::test]
async fn test_mcp_content_types_to_ai_content_resource_link() {
    let uri = "https://example.com/resource";
    let block = json!({
        "type": "resource_link", "uri": uri, "name": "test_resource", "mimeType": "application/json",
    });
    assert_eq!(
        media(&content(&block).await),
        ("uri", uri, Some("application/json"))
    );
}

#[tokio::test]
async fn test_mcp_content_types_to_ai_content_embedded_resource_text() {
    let block = json!({"type": "resource", "resource": {
        "uri": "file://test.txt", "mimeType": "text/plain", "text": "Embedded text content",
    }});
    assert_eq!(
        content(&block).await.as_text(),
        Some("Embedded text content")
    );
}

#[tokio::test]
async fn test_mcp_content_types_to_ai_content_embedded_resource_blob() {
    let uri = "data:application/octet-stream;base64,dGVzdCBkYXRh";
    let block = json!({"type": "resource", "resource": {
        "uri": "file://test.bin", "mimeType": "application/octet-stream", "blob": uri,
    }});
    let expected = ("data", uri, Some("application/octet-stream"));
    assert_eq!(media(&content(&block).await), expected);
}

#[tokio::test]
async fn test_mcp_content_types_to_ai_content_tool_use_and_tool_result() {
    let call = json!({"type": "tool_use", "id": "call-1", "name": "calculator", "input": {"x": 1}});
    let result = json!({
        "type": "tool_result", "toolUseId": "call-1", "isError": true,
        "content": [{"type": "text", "text": "done"}],
    });
    let call = content(&call).await;
    let call = call.as_function_call().unwrap();
    assert_eq!(
        (call.call_id.as_str(), call.name.as_str()),
        ("call-1", "calculator")
    );
    assert_eq!(Value::Object(call.arguments_map()), json!({"x": 1}));
    let result = content(&result).await;
    let result = result.as_function_result().unwrap();
    assert_eq!(result.call_id, "call-1");
    assert_eq!(result.result, Some(json!("done")));
    assert_eq!(result.exception.as_deref(), Some(""));
}

fn blocks(contents: Vec<Content>) -> Vec<Value> {
    message_blocks(&Message::new(Role::USER, contents))
}

fn file(uri: &str, media_type: &str) -> Content {
    Content::uri(uri, Some(media_type)).unwrap()
}

#[test]
fn test_ai_content_to_mcp_content_types_text() {
    let expected = [json!({"type": "text", "text": "Sample text"})];
    assert_eq!(blocks(vec![Content::text("Sample text")]), expected);
}

// The protocol wants the base64 text. Python writes the whole address there.

#[test]
fn test_ai_content_to_mcp_content_types_data_image() {
    let image = file("data:image/png;base64,eHl6", "image/png");
    let expected = [json!({"type": "image", "data": "eHl6", "mimeType": "image/png"})];
    assert_eq!(blocks(vec![image]), expected);
}

#[test]
fn test_ai_content_to_mcp_content_types_data_audio() {
    let audio = file("data:audio/mpeg;base64,eHl6", "audio/mpeg");
    let expected = [json!({"type": "audio", "data": "eHl6", "mimeType": "audio/mpeg"})];
    assert_eq!(blocks(vec![audio]), expected);
}

#[test]
fn test_ai_content_to_mcp_content_types_data_binary() {
    let media_type = "application/octet-stream";
    let binary = file("data:application/octet-stream;base64,eHl6", media_type);
    let blocks = blocks(vec![binary]);
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0]["type"], "resource");
    assert_eq!(blocks[0]["resource"]["blob"], "eHl6");
    assert_eq!(blocks[0]["resource"]["mimeType"], media_type);
}

#[test]
fn test_ai_content_to_mcp_content_types_uri() {
    let blocks = blocks(vec![file(
        "https://example.com/resource",
        "application/json",
    )]);
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0]["type"], "resource_link");
    assert_eq!(blocks[0]["uri"], "https://example.com/resource");
    assert_eq!(blocks[0]["mimeType"], "application/json");
}

#[test]
fn test_prepare_message_for_mcp() {
    let image = file("data:image/png;base64,eHl6", "image/png");
    let blocks = blocks(vec![Content::text("test"), image]);
    let kinds: Vec<_> = blocks.iter().map(|block| &block["type"]).collect();
    assert_eq!(kinds, ["text", "image"]);
}

#[test]
fn test_prepare_message_for_mcp_skips_unsupported_content() {
    let unsupported = Content::from(OtherContent {
        type_name: "annotations".into(),
        ..OtherContent::default()
    });
    let expected = [json!({"type": "text", "text": "kept"})];
    assert_eq!(blocks(vec![Content::text("kept"), unsupported]), expected);
}

#[tokio::test]
async fn test_get_input_model_from_mcp_tool_parametrized() {
    let customer = json!({
        "type": "object",
        "properties": {"customer_id": {"type": "integer"}},
        "required": ["customer_id"],
    });
    let user = json!({
        "type": "object",
        "properties": {
            "id": {"type": "integer", "description": "User ID"},
            "name": {"type": "string", "description": "User name"},
        },
        "required": ["id", "name"],
    });
    let dates = json!({
        "type": "object",
        "properties": {"start": {"type": "string"}, "end": {"type": "string"}},
        "required": ["start", "end"],
    });
    let filters = json!({
        "type": "object",
        "properties": {
            "date_range": dates,
            "categories": {"type": "array", "items": {"type": "string"}},
        },
        "required": ["date_range"],
    });
    let object = |properties: Value| json!({"type": "object", "properties": properties});
    let schemas = [
        (
            "basic_types",
            object(json!({"param1": {"type": "string"}, "param2": {"type": "number"}})),
        ),
        ("nested_object", object(json!({"params": customer}))),
        (
            "ref_schema",
            json!({
                "type": "object",
                "properties": {"params": {"$ref": "#/$defs/CustomerIdParam"}},
                "required": ["params"],
                "$defs": {"CustomerIdParam": customer},
            }),
        ),
        (
            "array_of_strings",
            object(json!({
                "tags": {"type": "array", "description": "List of tags", "items": {"type": "string"}},
            })),
        ),
        (
            "array_of_objects",
            object(json!({"users": {"type": "array", "items": user}})),
        ),
        (
            "deeply_nested",
            object(json!({"query": object(json!({"filters": filters}))})),
        ),
        ("empty_schema", object(json!({}))),
        (
            "unresolvable_ref",
            json!({
                "type": "object",
                "properties": {"data": {"$ref": "#/$defs/NonExistent"}},
                "$defs": {},
            }),
        ),
        (
            "array_no_items",
            object(json!({"items": {"type": "array"}})),
        ),
        (
            "object_no_properties",
            object(json!({"config": {"type": "object"}})),
        ),
    ];
    let definitions = schemas
        .iter()
        .map(|(name, schema)| tool_with(name, schema.clone()));
    let fake = FakeServer::new().with_tools(definitions);
    let list = tools(&fake.server()).await;
    assert_eq!(list.len(), schemas.len());
    for (tool, (name, schema)) in list.iter().zip(&schemas) {
        assert_eq!(tool.name(), *name);
        assert_eq!(*tool.spec().parameters, *schema, "{name}");
    }
}

/// The schema of a prompt with these arguments.
async fn prompt_schema(arguments: Value) -> Value {
    let prompt = json!({"name": "test_prompt", "arguments": arguments});
    let fake = FakeServer::new().with_prompts([prompt]);
    let list = tools(&fake.server()).await;
    (*list[0].spec().parameters).clone()
}

#[tokio::test]
async fn test_get_input_model_from_mcp_prompt() {
    let schema = prompt_schema(json!([
        {"name": "arg1", "description": "First argument", "required": true},
        {"name": "arg2", "description": "Second argument", "required": false},
    ]))
    .await;
    assert_eq!(schema["type"], "object");
    assert_eq!(schema["properties"].as_object().unwrap().len(), 2);
    assert_eq!(schema["required"], json!(["arg1"]));
}

#[tokio::test]
async fn test_get_input_model_from_mcp_prompt_argument_without_description() {
    let tone = json!({"name": "tone", "description": "Tone of voice"});
    let schema = prompt_schema(json!([{"name": "topic", "required": true}, tone])).await;
    assert_eq!(schema["properties"]["topic"], json!({"type": "string"}));
    let expected = json!({"type": "string", "description": "Tone of voice"});
    assert_eq!(schema["properties"]["tone"], expected);
}

#[tokio::test]
async fn test_get_input_model_from_mcp_prompt_without_arguments() {
    let schema = prompt_schema(json!([])).await;
    assert_eq!(schema, json!({"type": "object", "properties": {}}));
}
