//! Inputs that no test of Python has, each one with the answer of Python 1.29.0. Python ran on all of them.

use agent_framework_types::{
    Annotation, Content, CoordinateSpace, Letters, Message, ToolOutput,
    detect_media_type_of_base64, spaced_json,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, from_str, from_value, json, to_value};

/// What a content is after a read and a write.
const CONTENTS: &str = r#"
{"type":""} => error
{"type":null} => error
{} => error
{"type":"function_call","call_id":"c","name":"n","hosted":null} => error
{"type":"function_call","call_id":"c","name":"n","server_name":"","additional_properties":{"server_label":"x"}} => error
{"type":"function_call","call_id":"c","name":"n","server_name":"x","additional_properties":{"server_label":""}} => error
{"type":"function_call","call_id":"c","name":"n","server_name":"x","additional_properties":{"server_label":null}} => {"type":"function_call","call_id":"c","name":"n","server_name":"x","hosted":false,"additional_properties":{"server_label":null}}
{"type":"function_call","call_id":"c","name":"n","server_name":null,"hosted":false,"additional_properties":{"server_label":"x"}} => {"type":"function_call","call_id":"c","name":"n","server_name":"x","hosted":false,"additional_properties":{"server_label":"x"}}
{"type":"function_call","call_id":"c","name":"n","additional_properties":{"server_label":5}} => error
{"type":"file","additional_properties":{"server_label":5}} => error
{"type":"error","error_code":"","message":""} => {"type":"error","message":"","error_code":"","additional_properties":{}}
{"type":"error","error_code":"","message":"m"} => {"type":"error","message":"m","error_code":"","additional_properties":{}}
{"type":"error","error_code":"E"} => {"type":"error","error_code":"E","additional_properties":{}}
{"type":"error","message":""} => {"type":"error","message":"","additional_properties":{}}
{"type":"mcp_server_tool_result","call_id":"c","exception":"secret"} => {"type":"mcp_server_tool_result","call_id":"c","exception":"FunctionInvocationError","additional_properties":{}}
{"type":"file","exception":"secret"} => {"type":"file","exception":"FunctionInvocationError","additional_properties":{}}
{"type":"file","exception":""} => {"type":"file","exception":"FunctionInvocationError","additional_properties":{}}
{"type":"text","text":"x","exception":"secret"} => {"type":"text","text":"x","exception":"FunctionInvocationError","additional_properties":{}}
{"type":"search_tool_result","call_id":"c","tool_name":"t","exception":"secret"} => {"type":"search_tool_result","call_id":"c","exception":"FunctionInvocationError","tool_name":"t","additional_properties":{}}
{"type":"file","merge_mode":"append"} => error
{"type":"file","hosted":false} => error
{"type":"file","hosted":null,"name":null} => {"type":"file","additional_properties":{}}
{"type":"text","text":"x","annotations":[],"additional_properties":null} => {"type":"text","text":"x","additional_properties":{},"annotations":[]}
{"type":"text","text":"x","name":"n","call_id":"c"} => {"type":"text","text":"x","call_id":"c","name":"n","additional_properties":{}}
{"type":"mcp_server_tool_result","call_id":"c","output":[]} => {"type":"mcp_server_tool_result","call_id":"c","output":[],"additional_properties":{}}
{"type":"mcp_server_tool_result","call_id":"c","output":null} => {"type":"mcp_server_tool_result","call_id":"c","additional_properties":{}}
{"type":"mcp_server_tool_result","call_id":"c","output":{"type":"text","text":"x","additional_properties":{}}} => {"type":"mcp_server_tool_result","call_id":"c","output":{"type":"text","text":"x","additional_properties":{}},"additional_properties":{}}
{"type":"mcp_server_tool_result","call_id":"c","output":[[{"type":"text","text":"x","additional_properties":{}}]]} => {"type":"mcp_server_tool_result","call_id":"c","output":[[{"type":"text","text":"x","additional_properties":{}}]],"additional_properties":{}}
{"type":"mcp_server_tool_result","call_id":"c","output":[{"type":"function_result","call_id":"i","exception":"secret","additional_properties":{}}]} => {"type":"mcp_server_tool_result","call_id":"c","output":[{"type":"function_result","call_id":"i","exception":"secret","additional_properties":{}}],"additional_properties":{}}
{"type":"mcp_server_tool_result","call_id":"c","output":[{"type":"function_result","call_id":"i","exception":"FunctionInvocationError","additional_properties":{}}]} => {"type":"mcp_server_tool_result","call_id":"c","output":[{"type":"function_result","call_id":"i","exception":"FunctionInvocationError","additional_properties":{}}],"additional_properties":{}}
{"type":"mcp_server_tool_result","call_id":"c","output":["a",1,null,false,1.5]} => {"type":"mcp_server_tool_result","call_id":"c","output":["a",1,null,false,1.5],"additional_properties":{}}
{"type":"image_generation_tool_result","outputs":{"type":"file","file_id":"x","additional_properties":{}}} => {"type":"image_generation_tool_result","outputs":{"type":"file","file_id":"x","additional_properties":{}},"additional_properties":{}}
{"type":"image_generation_tool_result","outputs":["a",null,3]} => {"type":"image_generation_tool_result","outputs":["a",null,3],"additional_properties":{}}
{"type":"image_generation_tool_result","outputs":""} => {"type":"image_generation_tool_result","outputs":"","additional_properties":{}}
{"type":"code_interpreter_tool_result","outputs":[]} => {"type":"code_interpreter_tool_result","outputs":[],"additional_properties":{}}
{"type":"function_result","call_id":"c","items":[],"result":null} => {"type":"function_result","call_id":"c","items":[],"additional_properties":{}}
{"type":"function_result","call_id":"c","result":0} => {"type":"function_result","call_id":"c","result":0,"additional_properties":{}}
{"type":"function_result","call_id":"c","result":false} => {"type":"function_result","call_id":"c","result":false,"additional_properties":{}}
"#;

/// The same for messages.
const MESSAGES: &str = r#"
{"role":"u"} => {"type":"message","role":"u","contents":[],"additional_properties":{}}
{"type":null,"role":"u"} => {"type":"message","role":"u","contents":[],"additional_properties":{}}
{"type":"","role":"u"} => {"type":"message","role":"u","contents":[],"additional_properties":{}}
{"type":"message","role":"u","contents":null} => {"type":"message","role":"u","contents":[],"additional_properties":{}}
{"role":"u","contents":"ab"} => {"type":"message","role":"u","contents":[{"type":"text","text":"ab","additional_properties":{}}],"additional_properties":{}}
{"role":"u","contents":["a",null,"",{"type":"text"}]} => {"type":"message","role":"u","contents":[{"type":"text","text":"a","additional_properties":{}},{"type":"text","text":"","additional_properties":{}},{"type":"text","text":"","additional_properties":{}}],"additional_properties":{}}
{"role":"u","contents":[]} => {"type":"message","role":"u","contents":[],"additional_properties":{}}
{"role":"u","contents":[{"text":"x"}]} => error
{"contents":[]} => error
{"role":"u","additional_properties":null} => {"type":"message","role":"u","contents":[],"additional_properties":{}}
{"role":"u","message_id":"","author_name":""} => {"type":"message","role":"u","contents":[],"author_name":"","message_id":"","additional_properties":{}}
{"type":"Message","role":"u"} => error
{"role":"u","contents":[5]} => error
"#;

fn check<T: DeserializeOwned + Serialize>(cases: &str) {
    for line in cases.lines().filter(|line| !line.is_empty()) {
        let (input, expected) = line.split_once(" => ").unwrap();
        let written = from_str::<T>(input).map(|value| to_value(value).unwrap());
        if expected == "error" {
            assert!(written.is_err(), "{line}");
        } else {
            let expected: Value = from_str(expected).unwrap();
            assert_eq!(written.unwrap(), expected, "{line}");
        }
    }
}

#[test]
fn contents_are_read_as_python_reads_them() {
    check::<Content>(CONTENTS);
}

#[test]
fn messages_are_read_as_python_reads_them() {
    check::<Message>(MESSAGES);
}

#[test]
fn addresses_are_read_as_python_reads_them() {
    for (address, expected) in [
        ("data:", None),
        ("data:,", Some(("data", Some("text/plain")))),
        ("data:;,", Some(("data", Some("text/plain")))),
        ("data:;base64,", Some(("data", Some("text/plain")))),
        ("data:;base64;,x", None),
        ("data:text/plain;,x", Some(("data", Some("text/plain")))),
        ("data:text/plain; base64,x", None),
        ("data:a;BASE64,x", None),
        ("data:a;b=;base64,YQ==", Some(("data", Some("a")))),
        ("data:a;base64=1,YQ==", Some(("data", Some("a")))),
        ("data:a", None),
        ("DATA:,x", Some(("uri", None))),
        ("data:a,b,c;base64,", Some(("data", Some("a")))),
        ("http:", Some(("uri", None))),
        ("a:b", Some(("uri", None))),
        (":", Some(("uri", None))),
        ("://", Some(("uri", None))),
        ("", None),
        ("x", None),
        (" data:,x", Some(("uri", None))),
        (
            "data:a/b;q=\"x,y\";base64,YQ==",
            Some(("data", Some("a/b"))),
        ),
        ("data: ;base64,YQ==", Some(("data", Some(" ")))),
        ("S3://b", Some(("uri", None))),
    ] {
        let content = Content::uri(address, None).ok();
        let found = content
            .as_ref()
            .map(|content| (content.type_name(), content.media_type()));
        assert_eq!(found, expected, "{address}");
    }
}

#[test]
fn strict_base64_is_the_one_of_python() {
    for (data, expected) in [
        ("", Ok(None)),
        ("=", Err(())),
        ("==", Err(())),
        ("====", Err(())),
        ("aGk", Err(())),
        ("aGk=", Ok(None)),
        ("aGk==", Err(())),
        ("aGk===", Err(())),
        ("YQ=", Err(())),
        ("YQ==", Ok(None)),
        ("YR==", Ok(None)),
        ("YQ==YQ==", Err(())),
        ("Y=Q=", Err(())),
        ("aGVsbG9=", Ok(None)),
        ("aG\nk=", Err(())),
        ("aGk= ", Err(())),
        ("_-==", Err(())),
        ("iVBORw0KGgo=", Ok(Some("image/png"))),
        ("iVBORw0KGgp=", Ok(Some("image/png"))),
        ("é", Err(())),
    ] {
        let found = detect_media_type_of_base64(data).map_err(|_| ());
        assert_eq!(found, expected, "{data:?}");
    }
}

/// Python wrote each number. It must come back with the same digits, else a saved session changes each time it is read.
#[test]
fn numbers_keep_the_digits_of_python() {
    for number in [
        "0.0",
        "-0.0",
        "1.0",
        "1000000000000000.0",
        "1e+16",
        "1.5e+16",
        "1.2345678901234568e+17",
        "0.0001",
        "1e-05",
        "1.5e-05",
        "0.000123",
        "1e-07",
        "2.5e-300",
        "1e+300",
        "1.7976931348623157e+308",
        "5e-324",
        "0.1",
        "100000.5",
        "12345678.9",
        "1e+22",
        "1e+21",
        "-1e-06",
        "5.206929373891544e-17",
        "-0.0009690455776722975",
        "1909398020362900.2",
    ] {
        let value: Value = from_str(number).unwrap();
        assert_eq!(spaced_json(&value, Letters::Ascii, false), number);
    }
}

#[test]
fn the_canonical_text_has_sorted_keys_and_no_spaces() {
    // `json.dumps(value, sort_keys=True, separators=(",", ":"))`
    let value = json!({"b": [1, 1.0, 1e16, null], "a": {"é": "x, y: z", "d": true}});
    let text = agent_framework_types::canonical_json(&value);
    assert_eq!(
        text,
        r#"{"a":{"d":true,"\u00e9":"x, y: z"},"b":[1,1.0,1e+16,null]}"#
    );
}

#[test]
fn the_delete_character_is_not_a_plain_letter() {
    let value = json!("a\u{7f}\u{9f}");
    let text = spaced_json(&value, Letters::Ascii, false);
    assert_eq!(text, r#""a\u007f\u009f""#);
    let text = spaced_json(&value, Letters::Unicode, false);
    assert_eq!(text, "\"a\u{7f}\u{9f}\"");
}

#[test]
fn an_empty_code_or_message_of_an_error_counts_as_none() {
    for (code, message, expected) in [
        ("", "", "Unknown error"),
        ("", "m", "m"),
        ("E", "", "Error E: "),
    ] {
        let content: Content =
            from_value(json!({"type": "error", "error_code": code, "message": message})).unwrap();
        assert_eq!(content.to_string(), expected);
    }
}

#[test]
fn regions_need_a_space_that_is_named_or_absent() {
    let span = json!([{"type": "text_span", "start_index": 3, "end_index": 3},
        {"type": "text_span", "start_index": 1.0, "end_index": 2}, {"start_index": 0, "end_index": 2}]);
    let spans = |space: Option<Value>| {
        let mut annotation = Annotation::citation().with("annotated_regions", span.clone());
        if let Some(space) = space {
            annotation = annotation.with("annotated_regions_coordinate_space", space);
        }
        [CoordinateSpace::Content, CoordinateSpace::Source]
            .map(|space| annotation.text_spans(space).len())
    };
    assert_eq!(spans(None), [1, 0]);
    assert_eq!(spans(Some(json!("source"))), [0, 1]);
    assert_eq!(spans(Some(json!(null))), [0, 0]);
    assert_eq!(spans(Some(json!("other"))), [0, 0]);
}

#[test]
fn a_list_of_a_tool_is_equal_after_a_read() {
    let content = Content::text("x");
    for output in [
        ToolOutput::from(json!([])),
        json!(["a", 1, null]).into(),
        json!([[1], {"type": "text"}]).into(),
        ToolOutput::List(vec![json!([1]).into(), content.clone().into()]),
    ] {
        let result = Content::mcp_result("c", output);
        let restored: Content = from_value(to_value(&result).unwrap()).unwrap();
        assert_eq!(restored, result);
        assert_eq!(result, restored);
    }
    // A content is not the JSON that it writes.
    let json = ToolOutput::from(Value::Object(content.to_json()));
    assert_ne!(ToolOutput::from(content), json);
    assert_ne!(
        ToolOutput::from(json!([1])),
        ToolOutput::from(json!([1, 2]))
    );
}
