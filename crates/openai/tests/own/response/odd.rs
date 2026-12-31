//! Input that is a little wrong. Python reads most of it too. One odd value must not lose a whole answer.

use agent_framework_core::types::{
    Arguments, ChatResponse, ContentKind, ErrorKind, FinishReason, UsageDetails,
};
use agent_framework_openai::response::{RawJson, ServiceError, read_body, service_error};
use http::{HeaderMap, StatusCode};
use serde_json::{Value, json};

use crate::answers::{
    Read, added, answer, body, contents, context, delta, done, only, read, read_stream, stream,
    types, whole_part, with,
};

fn end() -> Value {
    json!({"type": "response.completed", "response": with(json!({"id": "resp_1"}))})
}

/// Reads these lines before the end of an answer.
fn before_end(lines: &str) -> Read {
    read_stream(format!("{lines}{}", body(&[end()])), context())
}

/// A service that cuts a text at a number of UTF-16 units can cut an emoji in two.
#[test]
fn half_of_an_emoji_does_not_lose_the_answer() {
    let event = |text: &str| {
        body(&[delta("output_text", "msg_1", "TEXT")]).replace("TEXT", &format!("a{text}b"))
    };
    let read = before_end(&event(r"\ud83e\udd80"));
    assert_eq!(read.answer().text(), "a\u{1f980}b");
    for half in [r"\ud83e", r"\udd80", r"\ud83e\n", r"\ud83e\ud83e"] {
        let read = before_end(&event(half));
        assert!(read.answer().text().contains('\u{fffd}'), "{half}");
        let raw: &RawJson = read.updates[0].raw.get().unwrap();
        assert_eq!(raw.read::<Value>().unwrap()["item_id"], "msg_1");
    }
    // The end of the text has the whole letter.
    let text = [delta("output_text", "msg_1", "TEXT")];
    let halves = [r"\ud83e", r"\udd80"].map(|half| body(&text).replace("TEXT", half));
    let whole = body(&[whole_part("output_text", "msg_1", "text", "\u{1f980}")]);
    let read = before_end(&format!("{}{whole}", halves.concat()));
    assert_eq!(read.answer().text(), "\u{1f980}");

    let part = json!({"type": "output_text", "text": "TEXT"});
    let output = json!([{"type": "message", "id": "msg_1", "content": [part]}]);
    let whole = answer(output)
        .to_string()
        .replace("TEXT", r"\\ud83e \ud83e");
    let whole = read_body(whole.as_bytes(), &context()).unwrap();
    assert_eq!(whole.text(), "\\ud83e \u{fffd}");
}

/// Some services write a probability of zero like this.
#[test]
fn a_number_without_a_value_does_not_lose_the_answer() {
    let mut event = delta("output_text", "msg_1", "NaN -Infinity");
    event["logprobs"] = json!([{"token": "a", "logprob": "NUMBER"}]);
    for number in ["-Infinity", "Infinity", "NaN"] {
        let lines = body(&[event.clone()]).replace("\"NUMBER\"", number);
        let read = before_end(&lines);
        assert_eq!(read.answer().text(), "NaN -Infinity");
        let content = only(&read.updates[0].contents);
        let logprobs = &content.additional_properties["logprobs"];
        assert_eq!(logprobs[0]["logprob"], Value::Null);
    }
}

#[test]
fn the_last_of_two_equal_keys_counts() {
    let text = with(json!({"id": "resp_1"})).to_string();
    let text = text.replacen('{', r#"{"status":"in_progress","#, 1);
    let check = |answer: &ChatResponse| {
        assert_eq!(answer.response_id.as_deref(), Some("resp_1"));
        assert_eq!(answer.finish_reason, Some(FinishReason::STOP));
        assert_eq!(answer.continuation_token, None);
    };
    check(&read_body(text.as_bytes(), &context()).unwrap());
    let event = format!("data: {{\"type\":\"response.completed\",\"response\":{text}}}\n\n");
    check(read_stream(event, context()).answer());
}

/// Broken JSON stays an error, because something is lost.
#[test]
fn a_cut_event_is_not_repaired() {
    for data in [
        r#"{"type":"response.output_text.delta","delta":"a"#,
        r#"{"type":"response.completed","response":{"id":"resp_1","output":[{]}}"#,
        "{\"type\":\"response.output_text.delta\",\"delta\":\"a\tb\"}",
    ] {
        let read = before_end(&format!("data: {data}\n\n"));
        assert_eq!(read.updates.len(), 0, "{data}");
        assert_eq!(read.error().kind(), ErrorKind::ChatClientInvalidResponse);
    }
}

#[test]
fn a_field_of_an_odd_type_counts_as_absent() {
    let usage = json!({"input_tokens": 3, "output_tokens": 4, "total_tokens": 7});
    for (field, value) in [
        ("metadata", json!("x")),
        ("metadata", json!([1])),
        ("created_at", json!("1000000000")),
        ("created_at", json!(1e300)),
        ("store", json!("yes")),
        ("model", json!({"name": "m"})),
        ("output", json!([null, "x", 5, {"type": 5}])),
        ("output", json!({})),
        ("conversation", json!("conv_1")),
        ("incomplete_details", json!("x")),
        ("error", json!("x")),
    ] {
        let mut answer = with(json!({"id": "resp_1", "usage": usage}));
        answer[field] = value;
        let whole = read(&answer, &context()).unwrap();
        let event = json!({"type": "response.completed", "response": answer});
        let events = body(&[delta("output_text", "msg_1", "12"), event]);
        let read = read_stream(events, context());
        assert_eq!(read.answer().text(), "12", "{field}");
        for answer in [&whole, read.answer()] {
            assert_eq!(answer.response_id.as_deref(), Some("resp_1"));
            assert_eq!(answer.finish_reason, Some(FinishReason::STOP));
            let usage = answer.usage_details.as_ref().unwrap();
            assert_eq!(usage.get(UsageDetails::TOTAL), Some(7), "{field}");
        }
    }
}

/// Some services count in numbers with a point.
#[test]
fn a_count_of_tokens_can_have_a_point() {
    let usage = json!({
        "input_tokens": 3.0,
        "output_tokens": 4.5,
        "total_tokens": 7.0,
        "output_tokens_details": {"reasoning_tokens": 2.0},
    });
    let answer = read(&with(json!({"usage": usage})), &context()).unwrap();
    let expected = UsageDetails::new()
        .with(UsageDetails::INPUT, 3)
        .with(UsageDetails::TOTAL, 7)
        .with(UsageDetails::REASONING, 2)
        .with("openai.reasoning_tokens", 2);
    assert_eq!(answer.usage_details, Some(expected));
}

#[test]
fn an_event_without_data_is_no_event() {
    let text = body(&[delta("output_text", "msg_1", "12")]);
    let read = before_end(&format!("data:\n\n{text}event: ping\ndata: \n\n"));
    assert_eq!(read.updates.len(), 2);
    assert_eq!(read.answer().text(), "12");
}

#[test]
fn the_mark_of_the_end_can_have_spaces() {
    let mut created = json!({"type": "response.created", "response": {"id": "resp_1"}});
    created["response"]["status"] = json!("completed");
    let read = read_stream(format!("{}data: [DONE] \n\n", body(&[created])), context());
    assert_eq!(read.answer().response_id.as_deref(), Some("resp_1"));
}

/// Other separators of lines are a part of the text.
#[test]
fn only_line_ends_cut_a_line() {
    let text = "a\u{2028}b\u{2029}c\u{85}d";
    let read = before_end(&body(&[delta("output_text", "msg_1", text)]));
    assert_eq!(read.answer().text(), text);
}

fn refused(body: &str) -> (String, ServiceError) {
    let headers = HeaderMap::new();
    let error = service_error(StatusCode::BAD_GATEWAY, &headers, body.as_bytes());
    let cause: &ServiceError = error.downcast_ref().unwrap();
    (error.to_string(), cause.clone())
}

/// A gateway answers with a page or a plain text. It is all that the caller has to find the cause.
#[test]
fn an_error_without_json_keeps_its_text() {
    let (text, cause) = refused(" upstream connect error\n");
    assert!(text.contains("HTTP 502: upstream connect error"), "{text}");
    assert_eq!(cause.body, "upstream connect error");

    let page = format!("<html>{}</html>", "\u{fc}".repeat(5_000));
    let (text, cause) = refused(&page);
    assert!(text.contains("<html>") && text.len() < 2_000, "{text}");
    assert_eq!(cause.body, page);

    let (text, cause) = refused("");
    assert!(text.ends_with("HTTP 502"), "{text}");
    assert_eq!(cause.body, Value::Null);
}

#[test]
fn the_text_of_an_error_can_be_at_other_places() {
    for (body, code, message) in [
        (json!({"detail": "Not found"}), None, Some("Not found")),
        (json!({"message": "No quota"}), None, Some("No quota")),
        (json!({"error": "Down"}), None, Some("Down")),
        (
            json!({"error": true, "message": "Down", "code": 7}),
            Some("7"),
            Some("Down"),
        ),
        (
            json!({"error": {"type": "x"}, "message": "Down", "code": "c"}),
            Some("c"),
            Some("Down"),
        ),
        (
            json!({"error": {"message": "Inner"}, "message": "Outer"}),
            None,
            Some("Inner"),
        ),
        (json!({"detail": [{"loc": ["model"]}]}), None, None),
    ] {
        let (text, cause) = refused(&body.to_string());
        assert_eq!(cause.code.as_deref(), code, "{body}");
        assert_eq!(cause.message.as_deref(), message, "{body}");
        assert!(text.contains(message.unwrap_or("HTTP 502")), "{text}");
        assert_ne!(cause.body, Value::Null);

        let mut event = body.clone();
        event["type"] = json!("error");
        let read = read_stream(crate::answers::body(&[event]), context());
        let cause: &ServiceError = read.error().downcast_ref().unwrap();
        assert_eq!(cause.code.as_deref(), code, "{body}");
        assert_eq!(cause.message.as_deref(), message, "{body}");
    }
}

#[test]
fn an_error_event_can_be_a_plain_text() {
    let read = before_end("event: error\ndata: Too many requests\n\n");
    let cause: &ServiceError = read.error().downcast_ref().unwrap();
    assert_eq!(cause.message.as_deref(), Some("Too many requests"));
    let read = before_end("event: error\ndata:\n\n");
    assert!(read.error().downcast_ref::<ServiceError>().is_some());
}

/// The arguments of the second call must never start the first one.
#[test]
fn arguments_never_go_to_another_call() {
    let call = |call_id: &str, name: &str| json!({"type": "function_call", "id": "fc", "call_id": call_id, "name": name});
    for second in [
        call("", "pay"),
        call("call_2", ""),
        json!({"type": "function_call"}),
    ] {
        let read = stream(&[
            added(&call("call_1", "look")),
            delta("function_call_arguments", "fc", r#"{"a":1}"#),
            added(&second),
            delta("function_call_arguments", "fc", r#"{"b":2}"#),
        ]);
        let contents = read.contents();
        let call = only(&contents).as_function_call().unwrap();
        let expected = Arguments::Text(r#"{"a":1}"#.into());
        assert_eq!(call.arguments, Some(expected), "{second}");
    }
}

/// Without an id nobody knows which arguments belong to which call.
#[test]
fn mcp_calls_without_an_id_get_no_arguments_of_others() {
    let item = |arguments: &str, output: Value| {
        json!({
            "type": "mcp_call",
            "name": "search",
            "arguments": arguments,
            "output": output,
        })
    };
    let read = stream(&[
        added(&item("", json!(null))),
        done(&item(r#"{"q":1}"#, json!("one"))),
        added(&item("", json!(null))),
        done(&item(r#"{"q":2}"#, json!("two"))),
    ]);
    let contents = read.contents();
    let arguments: Vec<_> = contents
        .iter()
        .filter_map(|content| match &content.kind {
            ContentKind::McpCall(call) => Some(call.arguments.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(arguments, vec![Some(Arguments::Text(String::new())); 2]);
}

/// The number in the title counts the documents. So a search that comes two times must not move them.
#[test]
fn a_search_counts_its_documents_one_time() {
    let search = |id: &str, address: &str| {
        let output = json!({"get_urls": [address]}).to_string();
        json!({"type": "azure_ai_search_call_output", "id": id, "output": output})
    };
    let citation = json!({
        "type": "response.output_text.annotation.added",
        "item_id": "msg_1",
        "content_index": 0,
        "annotation_index": 0,
        "annotation": {"type": "url_citation", "title": "doc_1", "url": "https://example.com"},
    });
    let first = search("s_1", "https://example.com/0");
    let empty = json!({"type": "azure_ai_search_call_output", "id": "s_2", "output": null});
    let events = [
        added(&first),
        done(&first),
        added(&empty),
        done(&search("s_2", "https://example.com/1")),
        citation,
    ];
    let contents = stream(&events).contents();
    let annotations = only(&contents).annotations.as_deref().unwrap();
    assert_eq!(
        annotations[0].0["additional_properties"]["get_url"],
        "https://example.com/1"
    );
}

/// The parts of a result as pairs: the type of the content, and its media type.
fn parts(output: Value) -> Vec<(String, Option<String>)> {
    let item = json!({"type": "function_call_output", "call_id": "call_1", "output": output});
    let contents = contents(json!([item]));
    let result = only(&contents).as_function_result().unwrap();
    let parts = result.items.as_deref().unwrap();
    let kinds = types(parts).into_iter().map(str::to_owned);
    let media = parts
        .iter()
        .map(|part| part.media_type().map(str::to_owned));
    kinds.zip(media).collect()
}

/// The list of Python 3.13 without the one of the system.
#[test]
fn the_name_of_a_file_gives_its_media_type() {
    for (name, expected) in [
        ("a.py", "text/x-python"),
        ("a.PDF", "application/pdf"),
        ("a.b.pdf", "application/pdf"),
        ("a.xml", "text/xml"),
        ("a.rtf", "text/rtf"),
        ("a.eml", "message/rfc822"),
        ("a.avif", "image/avif"),
        ("a.mpeg", "video/mpeg"),
        ("a.opus", "audio/opus"),
        (
            "a.docx",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        ),
        (".pdf", "application/octet-stream"),
        ("pdf", "application/octet-stream"),
        ("dir.pdf/x", "application/octet-stream"),
        ("a.unknown", "application/octet-stream"),
        ("", "application/octet-stream"),
    ] {
        let part = json!({"type": "input_file", "file_data": "aGk=", "filename": name});
        let expected = ("data".to_owned(), Some(expected.to_owned()));
        assert_eq!(parts(json!([part])), [expected], "{name}");
    }
}

#[test]
fn an_address_gives_its_media_type() {
    for (address, expected) in [
        ("https://example.com/a.png#part", Some("image/png")),
        ("https://example.com/a.png?x=1.pdf", Some("image/png")),
        ("https://example.com/A.PNG", Some("image/png")),
        ("https://example.sh", None),
        ("https://example.sh/", None),
        ("https://example.com/a.png/b", None),
    ] {
        let part = json!({"type": "input_image", "image_url": address});
        let expected = ("uri".to_owned(), expected.map(str::to_owned));
        assert_eq!(parts(json!([part])), [expected], "{address}");
    }
}

/// The bits after the last byte mean nothing. Python takes them, and refuses the other forms.
#[test]
fn data_of_a_file_is_read_as_python_reads_it() {
    for (data, expected) in [
        ("aGk=", "data"),
        ("aGl=", "data"),
        ("", "data"),
        ("data:text/plain;base64,aGk=", "data"),
        ("aGk", "text"),
        ("aGk=\n", "text"),
        ("aG-_", "text"),
        ("data:text/plain", "text"),
    ] {
        let found = parts(json!([{"type": "input_file", "file_data": data}]));
        assert_eq!(found[0].0, expected, "{data:?}");
    }
}

/// Each error of an item says that the answer is wrong, and not that a value of the program is wrong.
#[test]
fn a_screenshot_with_a_wrong_address_is_an_error_of_the_answer() {
    let item = json!({
        "type": "computer_call_output",
        "call_id": "call_1",
        "output": {"type": "computer_screenshot", "image_url": "nonsense"},
    });
    let whole = read(&answer(json!([item])), &context()).unwrap_err();
    let streamed = stream(&[done(&item)]).end.unwrap_err();
    for error in [whole, streamed] {
        assert_eq!(error.kind(), ErrorKind::ChatClientInvalidResponse);
        assert!(error.to_string().contains("scheme"), "{error}");
    }
}
