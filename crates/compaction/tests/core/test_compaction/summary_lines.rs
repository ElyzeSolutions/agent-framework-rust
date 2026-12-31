use agent_framework_compaction::message_line;
use agent_framework_core::types::{
    Content, ErrorContent, FunctionResult, HostedFile, Message, ToolOutput,
};
use serde_json::{Value, json};

use crate::support::{assistant, mcp_call, model, user};

fn weather() -> Content {
    Content::function_call("call_1", "get_weather", r#"{"city":"Seattle"}"#)
}

fn mail() -> Content {
    Content::function_call("call_1", "send_email", r#"{"to":"a@b.c"}"#)
}

/// The line for one content of a tool.
fn tool_line(number: usize, content: impl Into<Content>) -> String {
    message_line(number, &Message::tool(vec![content.into()]))
}

/// The line for a result with these parts.
fn items_line(call_id: &str, result: &str, items: Vec<Content>) -> String {
    let result = Some(Value::from(result));
    tool_line(
        1,
        FunctionResult {
            result,
            items: Some(items),
            ..FunctionResult::new(call_id, vec![])
        },
    )
}

fn error(message: Option<&str>, details: Option<&str>) -> Content {
    let (message, error_details) = (message.map(str::to_owned), details.map(str::to_owned));
    ErrorContent {
        message,
        error_details,
        ..ErrorContent::default()
    }
    .into()
}

fn assert_has(line: &str, parts: &[&str]) {
    for part in parts {
        assert!(line.contains(part), "{part} is missing in {line}");
    }
}

#[test]
fn test_format_summary_message_includes_function_call_details() {
    let line = message_line(1, &model(vec![weather()]));
    assert_has(
        &line,
        &["get_weather", r#"{"city":"Seattle"}"#, "[call_id=call_1]"],
    );
}

#[test]
fn test_format_summary_message_redacts_function_result_exception() {
    let failed = |call_id: &str, text: &str, exception: &str| {
        let mut content = Content::function_result(call_id, text);
        content.as_function_result_mut().unwrap().exception = Some(exception.to_owned());
        content
    };
    let diagnostic = "test-token-value at /srv/private/tool.py";
    let line = tool_line(2, failed("call_1", "42", diagnostic));
    assert_has(
        &line,
        &["function_result", "42", "error", "[call_id=call_1]"],
    );
    assert!(!line.contains(diagnostic));
    assert_has(
        &tool_line(3, failed("call_2", "failed", "")),
        &["error: failed"],
    );
}

#[test]
fn test_format_summary_message_renders_function_result_without_call_id() {
    let line = tool_line(3, Content::function_result("", "done"));
    assert_has(&line, &["done"]);
    assert!(!line.contains("call_id"));
}

#[test]
fn test_format_summary_message_only_labels_present_computer_screenshot() {
    let screenshot = Content::data(b"png", "image/png");
    let without = Content::computer_result("call_1", None).unwrap();
    let with = Content::computer_result("call_1", Some(screenshot)).unwrap();
    assert_eq!(
        tool_line(1, without),
        "1. [tool] computer_tool_result [call_id=call_1]"
    );
    assert_eq!(
        tool_line(1, with),
        "1. [tool] computer_tool_result: screenshot [call_id=call_1]"
    );
}

#[test]
fn test_format_summary_message_combines_tool_calls_with_text() {
    let message = model(vec![Content::text("I'll check the weather."), weather()]);
    assert_has(
        &message_line(4, &message),
        &["I'll check the weather.", "get_weather"],
    );
}

#[test]
fn test_format_summary_message_preserves_text_only_messages() {
    assert_eq!(
        message_line(5, &user("hello world")),
        "5. [user] hello world"
    );
    assert_eq!(message_line(6, &assistant("hi")), "6. [assistant] hi");
}

#[test]
fn test_format_summary_message_includes_mcp_tool_details() {
    let found = Content::mcp_result("mcp_1", vec![Content::text("found")]);
    let line = message_line(6, &model(vec![mcp_call("mcp_1"), found]));
    assert_has(
        &line,
        &["search", r#"{"query":"x"}"#, "[call_id=mcp_1]", "found"],
    );
}

#[test]
fn test_format_summary_message_includes_approval_request() {
    let request = Content::approval_request("approval_1", mail());
    let line = message_line(7, &model(vec![request]));
    assert_has(
        &line,
        &["approval_request", "send_email", "[id=approval_1]"],
    );
}

#[test]
fn test_format_summary_message_includes_approval_response() {
    let response = Content::approval_response("approval_1", true, Some(mail()));
    let line = message_line(8, &model(vec![response]));
    assert_has(&line, &["approval_response", "approved=True"]);
}

#[test]
fn test_format_summary_message_stringifies_non_json_mcp_result_without_crash() {
    // JSON has no dates. A map that is no content is the nearest value.
    let output = ToolOutput::Json(json!({"when": "2026-01-01"}));
    let line = tool_line(9, Content::mcp_result("mcp_1", output));
    assert_has(&line, &["2026", "[call_id=mcp_1]"]);
}

#[test]
fn test_format_summary_message_preserves_time_order_for_mixed_contents() {
    let texts = ["I'll check the weather.", "Please wait."].map(Content::text);
    let [before, after] = texts;
    let line = message_line(10, &model(vec![before, weather(), after]));
    let place = |text: &str| line.find(text).unwrap();
    assert!(place("I'll check the weather.") < place("function_call"));
    assert!(place("function_call") < place("Please wait."));
}

#[test]
fn test_format_summary_message_uses_tool_name_for_mcp_approval() {
    let request = Content::approval_request("approval_mcp_1", mcp_call("mcp_1"));
    let line = message_line(11, &model(vec![request]));
    assert_has(
        &line,
        &["approval_request", "search", "[id=approval_mcp_1]"],
    );
}

#[test]
fn test_format_summary_message_renders_error_items_for_rich_results() {
    let items = vec![error(Some("Execution error"), Some("ValueError: boom"))];
    let line = items_line("call_err_1", "", items);
    assert_has(
        &line,
        &[
            "Execution error",
            "ValueError: boom",
            "[call_id=call_err_1]",
        ],
    );
}

#[test]
fn test_format_summary_message_falls_back_to_result_when_items_render_empty() {
    let line = items_line("call_fb_1", "fallback result", vec![error(None, None)]);
    assert_has(&line, &["fallback result", "[call_id=call_fb_1]"]);
}

#[test]
fn test_format_summary_message_renders_mixed_text_and_error_items() {
    let failure = error(Some("Execution error"), Some("sandbox timed out"));
    let line = items_line(
        "call_mix_1",
        "",
        vec![Content::text("partial output"), failure],
    );
    assert_has(
        &line,
        &["partial output", "Execution error", "sandbox timed out"],
    );
}

#[test]
fn test_format_summary_message_renders_metadata_for_data_items() {
    let data = Content::data(b"some bytes", "application/octet-stream");
    let uri = data.to_json()["uri"].as_str().unwrap().to_owned();
    let line = items_line(
        "call_data_1",
        "",
        vec![data.with_property("path", "/output/result.png")],
    );
    assert_has(
        &line,
        &[
            "data content",
            "media_type=application/octet-stream",
            "path=/output/result.png",
        ],
    );
    assert!(!line.contains(&uri));
}

#[test]
fn test_format_summary_message_renders_metadata_for_uri_items() {
    let image = Content::uri("https://example.com/result.png", Some("image/png")).unwrap();
    let line = items_line("call_uri_1", "", vec![image]);
    assert_has(
        &line,
        &[
            "uri content",
            "uri=https://example.com/result.png",
            "media_type=image/png",
        ],
    );
}

#[test]
fn test_format_summary_message_renders_metadata_for_hosted_file_items() {
    let file = HostedFile {
        file_id: "file_1".to_owned(),
        media_type: Some("text/plain".to_owned()),
        name: Some("out.txt".to_owned()),
    };
    let line = items_line("call_file_1", "", vec![file.into()]);
    assert_has(
        &line,
        &["hosted_file content", "file_id=file_1", "name=out.txt"],
    );
}
