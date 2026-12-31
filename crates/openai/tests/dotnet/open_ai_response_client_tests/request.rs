//! What the client sends.

use agent_framework_core::ChatOptions;
use agent_framework_core::types::{
    Content, ContentKind, ErrorContent, FunctionResult, HostedFile, Message, Role,
};
use agent_framework_openai::request::{HostedMcpServer, McpApproval};
use serde_json::json;

use crate::requests::{Service, builder, hello, one_tool, send, stateless, user};

const PNG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

/// The approval of a tool that runs elsewhere says nothing to this service.
#[test]
fn tool_approval_response_non_mcp_tool_call_silently_ignored_non_streaming() {
    let approvals = || {
        [
            Content::approval_response(
                "req-ci-1",
                true,
                Some(Content::code_interpreter_call("ci-call-1", Vec::new())),
            ),
            Content::approval_response(
                "req-ig-1",
                false,
                Some(Content::image_generation_call("ig-call-1")),
            ),
        ]
    };
    let with = |content: Content| [content].into_iter().chain(approvals()).collect();
    assert_eq!(
        json!(stateless(&[user(with(Content::text("hello")))])),
        json!([{
            "type": "message",
            "role": "user",
            "content": [{"type": "input_text", "text": "hello"}],
        }])
    );
    let result = Content::function_result("call-1", "tool result");
    assert_eq!(
        json!(stateless(&[Message::tool(with(result))])),
        json!([{"type": "function_call_output", "call_id": "call-1", "output": "tool result"}])
    );
}

#[test]
fn user_message_with_various_content_types_converts_correctly() {
    let linked = || Content::uri("https://example.com/image.png", Some("image/png")).unwrap();
    let detail = |content: Content, detail: &str| {
        content.with_property("openai", json!({"image_detail": detail}))
    };
    let named = |mut content: Content, name: &str| {
        content.as_media_mut().unwrap().name = Some(name.into());
        content
    };
    let file = |id: &str, media_type: &str| {
        Content::new(ContentKind::HostedFile(HostedFile {
            file_id: id.into(),
            media_type: Some(media_type.into()),
            name: None,
        }))
    };
    let message = user(vec![
        Content::text("Check this image: "),
        linked(),
        detail(linked(), "high"),
        Content::data(PNG, "image/png"),
        detail(Content::data(PNG, "image/png"), "low"),
        named(Content::data("pdfdata", "application/pdf"), "doc.pdf"),
        file("file-img-456", "image/png"),
        detail(file("file-img-789", "image/jpeg"), "high"),
        Content::hosted_file("file-123"),
        Content::new(ContentKind::Error(ErrorContent {
            message: Some("I cannot process this".into()),
            error_code: Some("Refusal".into()),
            error_details: None,
        })),
    ]);
    let link = "https://example.com/image.png";
    let data = "data:image/png;base64,iVBORw0KGgo=";
    let pdf = "data:application/pdf;base64,cGRmZGF0YQ==";
    assert_eq!(
        json!(stateless(&[message])),
        json!([{
            "type": "message",
            "role": "user",
            "content": [
                {"type": "input_text", "text": "Check this image: "},
                {"type": "input_image", "image_url": link, "detail": "auto"},
                {"type": "input_image", "image_url": link, "detail": "high"},
                {"type": "input_image", "image_url": data, "detail": "auto"},
                {"type": "input_image", "image_url": data, "detail": "low"},
                {"type": "input_file", "file_data": pdf, "filename": "doc.pdf"},
                {"type": "input_image", "file_id": "file-img-456", "detail": "auto"},
                {"type": "input_image", "file_id": "file-img-789", "detail": "high"},
                {"type": "input_file", "file_id": "file-123"},
            ],
        }])
    );
}

#[test]
fn user_message_with_empty_text_creates_empty_input_part() {
    assert_eq!(
        json!(stateless(&[Message::user("")])),
        json!([{
            "type": "message",
            "role": "user",
            "content": [{"type": "input_text", "text": ""}],
        }])
    );
}

#[test]
fn tool_call_result_data_content_pdf_serializes_as_input_file() {
    let mut pdf = Content::data("pdfdata", "application/pdf");
    pdf.as_media_mut().unwrap().name = Some("report.pdf".into());
    let result = FunctionResult::new("call_pdf", vec![pdf]);
    let input = stateless(&[
        Message::user("test"),
        Message::new(Role::TOOL, vec![result.into()]),
    ]);
    assert_eq!(
        input[1],
        json!({
            "type": "function_call_output",
            "call_id": "call_pdf",
            "output": [{
                "type": "input_file",
                "file_data": "data:application/pdf;base64,cGRmZGF0YQ==",
                "filename": "report.pdf",
            }],
        })
    );
}

#[test]
fn request_headers_user_agent_contains_meai() {
    let service = Service::new();
    let seen = service.clone();
    let client = builder()
        .model("test-model")
        .api_key("test-key")
        .connect_with(|_| Ok(service))
        .build()
        .unwrap();
    let _ = send(&client, hello(ChatOptions::default()));
    let agent = &seen.request().headers["user-agent"];
    assert!(agent.to_str().unwrap().starts_with("agent-framework-rust/"));
}

/// A connector has no address, so its token has an own field.
#[test]
fn mcp_tool_call_with_case_insensitive_bearer_token_extracts_token() {
    for value in [
        "bearer test-token",
        "BEARER test-token",
        "BeArEr test-token",
        "  Bearer test-token",
        "Bearer test-token  ",
        "  Bearer test-token  ",
        "Bearer   test-token",
    ] {
        let tool = HostedMcpServer {
            name: "my-connector".into(),
            connector_id: Some("connector-id-123".into()),
            approval: Some(McpApproval::Never),
            headers: [("Authorization".to_owned(), value.to_owned())].into(),
            ..HostedMcpServer::default()
        };
        assert_eq!(
            one_tool(tool),
            json!({
                "type": "mcp",
                "server_label": "my-connector",
                "connector_id": "connector-id-123",
                "authorization": "test-token",
                "require_approval": "never",
            })
        );
    }
}
