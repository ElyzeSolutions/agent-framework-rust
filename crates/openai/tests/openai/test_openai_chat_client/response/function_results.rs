//! Results of functions that the service ran itself.

use agent_framework_core::types::{Content, ContentKind};
use serde_json::{Value, json};

use crate::answers::{added, contents, done, only, set, stream, types, update};

fn item(output: Value) -> Value {
    json!({
        "type": "function_call_output",
        "id": "fco_1",
        "call_id": "call_XXXX",
        "output": output,
        "status": "completed",
        "name": null,
    })
}

fn item_with(output: Value, fields: Value) -> Value {
    let mut item = item(output);
    set(&mut item, fields);
    item
}

/// The contents of the update for the start of an item.
fn started(item: &Value) -> Vec<Content> {
    update(added(item)).contents
}

fn result(content: &Content) -> &str {
    content.as_function_result().unwrap().text()
}

/// The parts of the result with this output.
fn parts(output: Value) -> Vec<Content> {
    let contents = started(&item(output));
    let result = only(&contents).as_function_result().unwrap();
    result.items.clone().unwrap()
}

#[test]
fn test_parse_chunk_from_openai_with_function_call_output_added() {
    let item = item(json!("Seattle KB says it is 72F."));
    let contents = started(&item);
    let content = only(&contents);
    assert_eq!(content.as_function_result().unwrap().call_id, "call_XXXX");
    assert_eq!(result(content), "Seattle KB says it is 72F.");
    assert_eq!(content.raw.get::<Value>(), Some(&item));
    assert_eq!(content.additional_properties["item_id"], "fco_1");
    assert_eq!(content.additional_properties["status"], "completed");
}

#[test]
fn test_parse_chunk_from_openai_function_call_output_added_maps_list_output_to_text_items() {
    let output = json!([
        {"type": "input_text", "text": "part one"},
        {"type": "input_text", "text": "part two"},
    ]);
    let contents = started(&item(output.clone()));
    let text = result(only(&contents));
    assert!(text.contains("part one") && text.contains("part two"));
    let parts = parts(output);
    let texts: Vec<_> = parts.iter().map(|part| part.as_text().unwrap()).collect();
    assert_eq!(texts, ["part one", "part two"]);
}

#[test]
fn test_parse_chunk_from_openai_function_call_output_added_ignores_missing_output() {
    assert_eq!(started(&item(json!(null))), []);
}

#[test]
fn test_parse_chunk_from_openai_function_call_output_done_emits_when_added_did_not() {
    let read = stream(&[added(&item(json!(null))), done(&item(json!("late result")))]);
    assert_eq!(read.updates[0].contents, []);
    assert_eq!(result(only(&read.updates[1].contents)), "late result");
}

#[test]
fn test_parse_chunk_from_openai_function_call_output_is_not_emitted_twice() {
    let item = item(json!("only once"));
    let read = stream(&[added(&item), done(&item)]);
    assert_eq!(read.updates[0].contents.len(), 1);
    assert_eq!(read.updates[1].contents, []);
}

#[test]
fn test_parse_chunk_from_openai_function_call_output_without_item_id_still_emits() {
    let contents = started(&item_with(json!("no id here"), json!({"id": ""})));
    let content = only(&contents);
    assert_eq!(result(content), "no id here");
    assert!(!content.additional_properties.contains_key("item_id"));
}

#[test]
fn test_parse_chunk_from_openai_function_call_output_keeps_tool_name() {
    let name = "search_knowledge_base";
    let contents = started(&item_with(json!("kb answer"), json!({"name": name})));
    assert_eq!(only(&contents).additional_properties["name"], name);
}

#[test]
fn test_parse_chunk_from_openai_function_call_output_without_call_id_is_skipped() {
    let item = item_with(json!("orphan result"), json!({"call_id": ""}));
    assert_eq!(started(&item), []);
}

#[test]
fn test_parse_chunk_from_openai_function_call_output_on_sdk_floor_without_name_field() {
    let contents = started(&json!({
        "type": "function_call_output",
        "id": "fco_floor",
        "call_id": "call_floor",
        "output": "floor result",
        "status": "completed",
    }));
    let content = only(&contents);
    assert_eq!(result(content), "floor result");
    assert!(!content.additional_properties.contains_key("name"));
}

#[test]
fn test_parse_chunk_from_openai_function_call_output_keeps_rich_parts_as_content() {
    let image = "https://example.com/c.png";
    let output = json!([
        {"type": "input_text", "text": "see chart: "},
        {"type": "input_image", "detail": "auto", "image_url": image},
    ]);
    let contents = started(&item(output.clone()));
    // The text of the result has no JSON of the image.
    assert_eq!(result(only(&contents)), "see chart: ");
    let parts = parts(output);
    assert_eq!(types(&parts), ["text", "uri"]);
    assert_eq!(parts[0].as_text(), Some("see chart: "));
    assert_eq!(parts[1].as_media().unwrap().uri, image);
    // The media type comes from the address.
    assert_eq!(parts[1].media_type(), Some("image/png"));
    assert_eq!(parts[1].additional_properties["detail"], "auto");
}

#[test]
fn test_parse_chunk_from_openai_function_call_output_maps_hosted_and_inline_files() {
    let parts = parts(json!([
        {"type": "input_file", "file_id": "file-abc", "filename": "report.pdf"},
        {"type": "input_file", "file_data": "aGVsbG8=", "filename": "note.txt"},
    ]));
    assert_eq!(types(&parts), ["hosted_file", "data"]);
    let ContentKind::HostedFile(file) = &parts[0].kind else {
        panic!("{parts:?}")
    };
    assert_eq!(file.file_id, "file-abc");
    let data = parts[1].as_media().unwrap();
    assert_eq!(data.uri, "data:text/plain;base64,aGVsbG8=");
    // The media type comes from the name of the file.
    assert_eq!(parts[1].media_type(), Some("text/plain"));
}

#[test]
fn test_parse_chunk_from_openai_function_call_output_degrades_an_unknown_part() {
    let parts = parts(json!([{"type": "input_future_thing", "payload": {"k": "v"}}]));
    let text = only(&parts).as_text().unwrap();
    assert!(text.contains("input_future_thing"), "{text}");
    assert!(text.contains(r#""k""#), "{text}");
}

#[test]
fn test_parse_chunk_from_openai_function_call_output_tolerates_unusable_base64() {
    let part = json!({
        "type": "input_file",
        "file_data": "not!valid!base64",
        "filename": "x.bin",
    });
    let parts = parts(json!([part]));
    let text = only(&parts).as_text().unwrap();
    assert!(text.contains("not!valid!base64"), "{text}");
}

/// Python makes its function for addresses fail. Here a `data:` address without its data does that.
#[test]
fn test_parse_chunk_from_openai_function_call_output_survives_a_failing_content_factory() {
    let address = "data:image/png;base64";
    assert!(Content::uri(address, None).is_err());
    let part = json!({"type": "input_image", "image_url": address, "detail": "auto"});
    let parts = parts(json!([part]));
    let text = only(&parts).as_text().unwrap();
    assert!(text.contains(address), "{text}");
}

#[test]
fn test_parse_chunk_from_openai_function_call_output_reads_a_data_uri_media_type() {
    let parts = parts(json!([{
        "type": "input_image",
        "image_url": "data:image/webp;base64,UklGRg==",
        "detail": "low",
    }]));
    assert_eq!(types(&parts), ["data"]);
    assert_eq!(parts[0].media_type(), Some("image/webp"));
}

#[test]
fn test_parse_chunk_from_openai_function_call_output_falls_back_to_octet_stream() {
    let parts = parts(json!([{"type": "input_file", "file_data": "aGVsbG8="}]));
    assert_eq!(types(&parts), ["data"]);
    assert_eq!(parts[0].media_type(), Some("application/octet-stream"));
}

#[test]
fn test_function_call_output_in_progress_does_not_claim_item() {
    for initial in [json!(""), json!([]), json!("partial result")] {
        for last in [json!("final result"), json!(""), json!([])] {
            let pending = item_with(initial.clone(), json!({"status": "in_progress"}));
            let completed = item(last.clone());
            let read = stream(&[added(&pending), done(&completed), done(&completed)]);
            assert_eq!(read.updates[0].contents, []);
            let content = only(&read.updates[1].contents);
            assert_eq!(content.as_function_result().unwrap().call_id, "call_XXXX");
            assert_eq!(result(content), last.as_str().unwrap_or_default());
            assert_eq!(content.raw.get::<Value>(), Some(&completed));
            assert_eq!(read.updates[2].contents, []);
        }
    }
}

#[test]
fn test_function_call_output_completed_empty_added_result_is_valid() {
    for output in [json!(""), json!([])] {
        let item = item(output);
        let read = stream(&[added(&item), done(&item)]);
        assert_eq!(result(only(&read.updates[0].contents)), "");
        assert_eq!(read.updates[1].contents, []);
    }
}

/// AG-UI shows the text of the result. Its Rust version does not exist, so the test checks this text and the parts.
#[test]
fn test_function_call_output_agui_emits_text_while_parser_preserves_rich_items() {
    let image = json!({
        "type": "input_image",
        "image_url": "https://example.com/chart.png",
        "detail": "auto",
    });
    let file = json!({"type": "input_file", "file_id": "file-abc"});
    let text = |text: &str| json!({"type": "input_text", "text": text});
    let cases = [
        (json!("hosted answer"), vec!["text"], "hosted answer"),
        (json!([image]), vec!["uri"], ""),
        (json!([file]), vec!["hosted_file"], ""),
        (
            json!([text("See chart."), image]),
            vec!["text", "uri"],
            "See chart.",
        ),
        (
            json!([text("See file."), file]),
            vec!["text", "hosted_file"],
            "See file.",
        ),
    ];
    for (output, expected_types, expected_text) in cases {
        let item = item(output);
        let read = stream(&[added(&item), done(&item)]);
        let contents: Vec<_> = read
            .updates
            .iter()
            .flat_map(|update| update.contents.clone())
            .collect();
        let content = only(&contents);
        assert_eq!(result(content), expected_text);
        let parts = content.as_function_result().unwrap().items.as_deref();
        let parts = parts.unwrap();
        assert_eq!(types(parts), expected_types);
        for part in parts {
            match &part.kind {
                ContentKind::Uri(media) => {
                    assert_eq!(media.uri, "https://example.com/chart.png");
                }
                ContentKind::HostedFile(file) => assert_eq!(file.file_id, "file-abc"),
                _ => {}
            }
        }
    }
}

#[test]
fn test_parse_response_from_openai_with_function_call_output() {
    let contents = contents(json!([item(json!("non-streaming KB result"))]));
    let content = only(&contents);
    assert_eq!(content.as_function_result().unwrap().call_id, "call_XXXX");
    assert_eq!(result(content), "non-streaming KB result");
}
