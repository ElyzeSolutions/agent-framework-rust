//! Code that the service runs.

use agent_framework_core::types::{
    CodeInterpreterCall, CodeInterpreterResult, Content, ContentKind, MergeMode,
};
use serde_json::{Value, json};

use crate::answers::{added, contents, done, only, set, stream, to_json, types, update};

fn call(content: &Content) -> &CodeInterpreterCall {
    match &content.kind {
        ContentKind::CodeInterpreterCall(call) => call,
        other => panic!("{other:?}"),
    }
}

fn result(content: &Content) -> &CodeInterpreterResult {
    match &content.kind {
        ContentKind::CodeInterpreterResult(result) => result,
        other => panic!("{other:?}"),
    }
}

fn code(content: &Content) -> &Content {
    only(call(content).inputs.as_deref().unwrap())
}

fn outputs(content: &Content) -> Vec<Value> {
    let outputs = result(content).outputs.iter().flatten();
    outputs.map(to_json).collect()
}

fn logs(text: &str) -> Value {
    json!({"type": "logs", "logs": text})
}

fn image(url: &str) -> Value {
    json!({"type": "image", "url": url})
}

fn text_json(text: &str) -> Value {
    json!({"type": "text", "text": text, "additional_properties": {}})
}

fn image_json(uri: &str) -> Value {
    json!({"type": "uri", "uri": uri, "media_type": "image", "additional_properties": {}})
}

#[test]
fn test_response_content_creation_with_code_interpreter() {
    let address = "https://example.com/image.png";
    let contents = contents(json!([{
        "type": "code_interpreter_call",
        "outputs": [logs("Code execution log"), image(address)],
        "code": "print('hello')",
    }]));
    let [call, result] = contents.as_slice() else {
        panic!("{contents:?}")
    };
    assert_eq!(code(call).as_text(), Some("print('hello')"));
    assert_eq!(
        outputs(result),
        [text_json("Code execution log"), image_json(address)]
    );
}

#[test]
fn test_parse_chunk_from_openai_code_interpreter() {
    let address = "https://example.com/plot.png";
    let update = update(added(&json!({
        "type": "code_interpreter_call",
        "outputs": [image(address)],
        "code": null,
    })));
    assert_eq!(outputs(only(&update.contents)), [image_json(address)]);
}

fn code_event(step: &str, field: &str, code: &str, number: u32) -> Value {
    let mut event = json!({
        "type": format!("response.code_interpreter_call_code.{step}"),
        "item_id": "ci_1",
        "output_index": 0,
        "sequence_number": number,
    });
    set(&mut event, json!({field: code}));
    event
}

fn check_order(content: &Content, number: u32) {
    let props = json!({"output_index": 0, "sequence_number": number, "item_id": "ci_1"});
    let mut expected = props.clone();
    set(&mut expected, json!({"openai": props}));
    assert_eq!(
        Value::Object(content.additional_properties.clone()),
        expected
    );
}

#[test]
fn test_parse_chunk_from_openai_code_interpreter_delta() {
    let update = update(code_event("delta", "delta", "import pandas as pd\n", 1));
    let content = only(&update.contents);
    assert_eq!(call(content).call_id.as_deref(), Some("ci_1"));
    assert_eq!(code(content).as_text(), Some("import pandas as pd\n"));
    check_order(content, 1);
}

#[test]
fn test_parse_chunk_from_openai_code_interpreter_done() {
    let text = "import pandas as pd\ndf = pd.DataFrame({'a': [1, 2, 3]})\nprint(df)";
    let update = update(code_event("done", "code", text, 5));
    let content = only(&update.contents);
    assert_eq!(call(content).call_id.as_deref(), Some("ci_1"));
    assert_eq!(code(content).as_text(), Some(text));
    check_order(content, 5);
    assert_eq!(content.merge_mode, Some(MergeMode::Replace));
    assert_eq!(code(content).merge_mode, Some(MergeMode::Replace));
}

#[test]
fn test_parse_chunk_from_openai_code_interpreter_output_item_done() {
    let address = "https://example.com/plot.png";
    let update = update(done(&json!({
        "type": "code_interpreter_call",
        "call_id": "ci_789",
        "id": "ci_789",
        "code": "print('hello')",
        "outputs": [logs("hello"), image(address)],
        "status": "completed",
    })));
    let [first, last] = update.contents.as_slice() else {
        panic!("{update:?}")
    };
    assert_eq!(call(first).call_id.as_deref(), Some("ci_789"));
    assert_eq!(code(first).as_text(), Some("print('hello')"));
    assert_eq!(first.merge_mode, Some(MergeMode::Replace));
    assert_eq!(code(first).merge_mode, Some(MergeMode::Replace));
    assert_eq!(result(last).call_id.as_deref(), Some("ci_789"));
    assert_eq!(last.merge_mode, Some(MergeMode::Replace));
    assert_eq!(outputs(last), [text_json("hello"), image_json(address)]);
}

#[test]
fn test_code_interpreter_streaming_sequence_does_not_duplicate_code_and_captures_outputs() {
    let item = |status: &str, code: Value, outputs: Value| {
        json!({
            "type": "code_interpreter_call",
            "call_id": "ci_1",
            "id": "ci_1",
            "code": code,
            "outputs": outputs,
            "status": status,
        })
    };
    let read = stream(&[
        added(&item("in_progress", json!(null), json!(null))),
        code_event("delta", "delta", "import pandas", 1),
        code_event("delta", "delta", " as pd", 2),
        code_event("done", "code", "import pandas as pd", 3),
        done(&item(
            "completed",
            json!("import pandas as pd"),
            json!([logs("pandas 2.1.0")]),
        )),
    ]);
    let contents = read.contents();
    assert_eq!(contents.len(), 2, "{:?}", types(&contents));
    let is_call = |content: &&Content| matches!(content.kind, ContentKind::CodeInterpreterCall(_));
    let (calls, results): (Vec<_>, Vec<_>) = contents.iter().partition(is_call);
    assert_eq!(code(calls[0]).as_text(), Some("import pandas as pd"));
    assert_eq!(outputs(results[0]), [text_json("pandas 2.1.0")]);
}
