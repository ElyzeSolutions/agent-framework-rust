//! What the model gets of a result.

use agent_framework_core::types::{Content, ContentKind};
use agent_framework_mcp::{ResultContent, tool_contents};
use serde_json::{Value, json};

use crate::support::object;

fn parse(result: Value) -> Vec<Content> {
    parse_as(result, ResultContent::default())
}

fn parse_as(result: Value, mode: ResultContent) -> Vec<Content> {
    tool_contents(&object(result), mode)
}

fn texts(contents: &[Content]) -> Vec<&str> {
    contents
        .iter()
        .map(|content| content.as_text().unwrap())
        .collect()
}

fn json_text(content: &Content) -> Value {
    serde_json::from_str(content.as_text().unwrap()).unwrap()
}

#[track_caller]
fn assert_file(content: &Content, media_type: &str, data: &str) {
    let ContentKind::Data(media) = &content.kind else {
        panic!("not a file: {content:?}");
    };
    assert_eq!(media.media_type.as_deref(), Some(media_type));
    assert_eq!(media.uri, format!("data:{media_type};base64,{data}"));
}

fn annotations(content: &Content) -> Value {
    serde_json::to_value(&content.annotations).unwrap()
}

#[test]
fn test_parse_tool_result_from_mcp() {
    let result = parse(json!({"content": [
        {"type": "text", "text": "Result text"},
        {"type": "image", "data": "eHl6", "mimeType": "image/png"},
        {"type": "text", "text": "After image"},
        {"type": "image", "data": "YWJj", "mimeType": "image/webp"},
    ]}));
    assert_eq!(result.len(), 4);
    assert_eq!(result[0].as_text(), Some("Result text"));
    assert_file(&result[1], "image/png", "eHl6");
    assert_eq!(result[2].as_text(), Some("After image"));
    assert_file(&result[3], "image/webp", "YWJj");
}

#[test]
fn test_parse_tool_result_from_mcp_single_text() {
    let result = parse(json!({"content": [{"type": "text", "text": "Simple result"}]}));
    assert_eq!(texts(&result), ["Simple result"]);
}

#[test]
fn test_parse_tool_result_from_mcp_meta_not_in_string() {
    let result = parse(json!({
        "content": [{"type": "text", "text": "Error occurred"}],
        "_meta": {"isError": true, "errorCode": "TOOL_ERROR"},
    }));
    assert_eq!(texts(&result), ["Error occurred"]);
}

#[test]
fn test_parse_tool_result_from_mcp_empty_content() {
    let result = parse(json!({"content": []}));
    assert_eq!(texts(&result), ["null"]);
    let result = Content::function_result("call_null", result);
    assert_eq!(
        result.as_function_result().unwrap().result,
        Some(json!("null"))
    );
}

#[test]
fn test_parse_tool_result_from_mcp_audio_content() {
    let audio = json!({"type": "audio", "data": "YXVkaW8=", "mimeType": "audio/wav"});
    let result = parse(json!({"content": [audio]}));
    assert_eq!(result.len(), 1);
    assert_file(&result[0], "audio/wav", "YXVkaW8=");
}

#[test]
fn test_parse_tool_result_from_mcp_blob_plain_base64() {
    let result = parse(json!({"content": [{"type": "resource", "resource": {
        "uri": "file://test.bin", "mimeType": "application/pdf", "blob": "dGVzdCBkYXRh",
    }}]}));
    assert_eq!(result.len(), 1);
    assert_file(&result[0], "application/pdf", "dGVzdCBkYXRh");
}

#[test]
fn test_parse_tool_result_from_mcp_resource_link_text_resource_and_unknown() {
    let unknown = json!({"type": "hologram", "depth": 3});
    let result = parse(json!({"content": [
        {
            "type": "resource_link", "uri": "https://example.com/resource", "name": "resource",
            "mimeType": "application/json",
        },
        {"type": "resource", "resource": {
            "uri": "file://prompt.txt", "mimeType": "text/plain", "text": "Embedded result",
        }},
        unknown,
    ]}));
    let ContentKind::Uri(link) = &result[0].kind else {
        panic!("not a link: {:?}", result[0]);
    };
    assert_eq!(link.uri, "https://example.com/resource");
    assert_eq!(result[1].as_text(), Some("Embedded result"));
    assert_eq!(json_text(&result[2]), unknown);
}

#[test]
fn test_parse_tool_result_from_mcp_structured_content_only() {
    let structured = json!({"Tables": [{"Name": "Sales", "Columns": ["Amount", "Date"]}]});
    let result = parse(json!({"content": [], "structuredContent": structured}));
    assert_eq!(result.len(), 1);
    assert_eq!(json_text(&result[0]), structured);
}

fn summary() -> Value {
    json!({
        "content": [{"type": "text", "text": "Summary"}],
        "structuredContent": {"data": [1, 2, 3]},
    })
}

#[test]
fn test_parse_tool_result_from_mcp_structured_content_with_text() {
    let result = parse(summary());
    assert_eq!(result.len(), 1);
    assert_eq!(json_text(&result[0]), json!({"data": [1, 2, 3]}));
}

#[test]
fn test_parse_tool_result_content_modes_for_complementary_and_duplicate_payloads() {
    let data = json!({"data": [1, 2, 3]});
    assert_eq!(
        texts(&parse_as(summary(), ResultContent::ContentFirst)),
        ["Summary"]
    );
    assert_eq!(
        texts(&parse_as(summary(), ResultContent::ContentOnly)),
        ["Summary"]
    );
    let structured_only = parse_as(summary(), ResultContent::StructuredOnly);
    assert_eq!(json_text(&structured_only[0]), data);
    let both = parse_as(summary(), ResultContent::Both);
    assert_eq!(both[0].as_text(), Some("Summary"));
    assert_eq!(json_text(&both[1]), data);

    let no_text = json!({"content": [], "structuredContent": {"x": 1}});
    let result = parse_as(no_text, ResultContent::ContentFirst);
    assert_eq!(json_text(&result[0]), json!({"x": 1}));
    let empty = json!({"content": [], "structuredContent": null});
    assert_eq!(
        texts(&parse_as(empty, ResultContent::ContentOnly)),
        ["null"]
    );
}

#[test]
fn test_structured_first_keeps_cited_content_and_attaches_url_citations() {
    let block = json!({
        "type": "url_citation", "url": "https://example.test/block", "title": "Block",
        "start_index": 0, "end_index": 4,
    });
    let aggregate = json!({"type": "url_citation", "url": "https://example.test/aggregate"});
    let structured = json!({"annotations": [block, aggregate, {"type": "other"}]});
    let result = parse(json!({
        "content": [{"type": "text", "text": "Mars is red.", "_meta": {"annotations": [block]}}],
        "structuredContent": structured,
        "_meta": {"source": "server"},
    }));
    assert_eq!(result.len(), 2);
    assert_eq!(result[0].as_text(), Some("Mars is red."));
    assert_eq!(json_text(&result[1]), structured);
    let expected = json!([{
        "type": "citation", "url": "https://example.test/block", "title": "Block",
        "annotated_regions": [{"type": "text_span", "start_index": 0, "end_index": 4}],
    }]);
    assert_eq!(annotations(&result[0]), expected);
    let expected = json!([{"type": "citation", "url": "https://example.test/aggregate"}]);
    assert_eq!(annotations(&result[1]), expected);
    for content in &result {
        assert_eq!(
            content.additional_properties["_meta"],
            json!({"source": "server"})
        );
    }
}

#[test]
fn test_cited_text_converts_multiple_utf16_spans_and_deduplicates() {
    let citation = |name: &str, start: u32, end: u32| {
        json!({
            "type": "url_citation", "url": format!("https://example.test/{name}"),
            "start_index": start, "end_index": end,
        })
    };
    let once = [
        citation("earth", 1, 3),
        citation("rocket", 4, 6),
        citation("invalid", 2, 6),
    ];
    let twice: Vec<_> = once.iter().chain(&once).collect();
    let text = "A\u{1f30e}B\u{1f680}C";
    let result = parse(json!({
        "content": [{"type": "text", "text": text, "_meta": {"annotations": twice}}],
    }));
    let cited = |name: &str, start: u32, end: u32| {
        json!({
            "type": "citation", "url": format!("https://example.test/{name}"),
            "annotated_regions": [{"type": "text_span", "start_index": start, "end_index": end}],
        })
    };
    let expected = json!([
        cited("earth", 1, 2),
        cited("rocket", 3, 4),
        {"type": "citation", "url": "https://example.test/invalid"},
    ]);
    assert_eq!(annotations(&result[0]), expected);
}

#[test]
fn test_structured_first_does_not_attach_url_citations_to_error_results() {
    let citation = json!({"type": "url_citation", "url": "https://example.test"});
    let result = parse(json!({
        "content": [{"type": "text", "text": "Search failed"}],
        "structuredContent": {"annotations": [citation]},
        "isError": true,
    }));
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].annotations, None);
}

#[test]
fn test_structured_first_attaches_unspanned_citations_without_search_text() {
    let url = "https://example.test/source";
    let citation = json!({"type": "url_citation", "url": url, "title": "Source"});
    let structured = json!({"annotations": [citation]});
    for content in [json!([]), json!([{"type": "text", "text": ""}])] {
        let result = parse(json!({"content": content, "structuredContent": structured}));
        assert_eq!(result.len(), 1);
        assert_eq!(json_text(&result[0]), structured);
        let expected = json!([{"type": "citation", "url": url, "title": "Source"}]);
        assert_eq!(annotations(&result[0]), expected);
    }
}

#[test]
fn test_structured_only_retains_unspanned_citations_from_result_metadata() {
    let shared = json!({
        "type": "url_citation", "url": "https://example.test/shared", "title": "Shared",
        "start_index": 0, "end_index": 4,
    });
    let aggregate = json!({"type": "url_citation", "url": "https://example.test/aggregate"});
    let block = json!({
        "type": "url_citation", "url": "https://example.test/block", "start_index": 0, "end_index": 4,
    });
    let resource = json!({"type": "url_citation", "url": "https://example.test/resource"});
    let empty = json!({"type": "url_citation", "url": "  "});
    let structured = json!({"annotations": [shared, aggregate, empty]});
    let result = json!({
        "content": [
            {"type": "text", "text": "Hidden prose", "_meta": {"annotations": [shared, block]}},
            {"type": "resource", "resource": {
                "uri": "file://search.txt", "text": "Hidden resource",
                "_meta": {"annotations": [resource]},
            }},
        ],
        "structuredContent": structured,
        "_meta": {"source": "server"},
    });
    let result = parse_as(result, ResultContent::StructuredOnly);
    assert_eq!(result.len(), 1);
    assert_eq!(json_text(&result[0]), structured);
    assert_eq!(
        result[0].additional_properties["_meta"],
        json!({"source": "server"})
    );
    let expected = json!([
        {"type": "citation", "url": "https://example.test/shared", "title": "Shared"},
        {"type": "citation", "url": "https://example.test/aggregate"},
        {"type": "citation", "url": "https://example.test/block"},
        {"type": "citation", "url": "https://example.test/resource"},
    ]);
    assert_eq!(annotations(&result[0]), expected);
}

#[test]
fn test_structured_only_does_not_publish_citations_without_a_successful_structured_result() {
    let citation = json!({"type": "url_citation", "url": "https://example.test/source"});
    let cases = [
        (Value::Null, false),
        (json!({"annotations": [citation]}), true),
    ];
    for (structured, is_error) in cases {
        let text =
            json!({"type": "text", "text": "Hidden prose", "_meta": {"annotations": [citation]}});
        let result =
            json!({"content": [text], "structuredContent": structured, "isError": is_error});
        let result = parse_as(result, ResultContent::StructuredOnly);
        assert_eq!(result.len(), 1);
        assert_eq!(json_text(&result[0]), structured);
        assert_eq!(result[0].annotations, None);
    }
}

#[test]
fn test_parse_tool_result_from_mcp_structured_content_none() {
    let result = json!({"content": [{"type": "text", "text": "Hello"}], "structuredContent": null});
    assert_eq!(texts(&parse(result)), ["Hello"]);
}
