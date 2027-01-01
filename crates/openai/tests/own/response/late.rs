//! Parts that come only at the end of an item or of the answer. A reader gets each part, and only one time.

use agent_framework_core::types::{ChatResponse, Content};
use serde_json::{Value, json};

use crate::answers::{
    added, answer, body, contents, context, delta, done, only, read_stream, stream, whole,
};

/// The first letters of the arguments do not make the end of the call unnecessary.
#[test]
fn the_end_of_a_call_completes_its_arguments() {
    let item = |arguments: &str| {
        json!({
            "type": "function_call", "id": "fc_1", "call_id": "call_1", "name": "pay",
            "arguments": arguments,
        })
    };
    let letters = |text| delta("function_call_arguments", "fc_1", text);
    for pieces in [vec![], vec!["{\"amo"], vec!["{\"amo", "unt\":1}"]] {
        let mut events = vec![added(&item(""))];
        events.extend(pieces.into_iter().map(letters));
        events.push(done(&item("{\"amount\":1}")));
        let contents = stream(&events).contents();
        let call = only(&contents).as_function_call().unwrap();
        assert_eq!(Value::from(call.arguments_map()), json!({"amount": 1}));
    }
}

fn thought(id: &str, texts: &[&str], summaries: &[&str]) -> Value {
    let parts = |kind: &str, texts: &[&str]| {
        let parts = texts.iter().map(|text| json!({"type": kind, "text": text}));
        Value::from(parts.collect::<Vec<_>>())
    };
    json!({
        "type": "reasoning", "id": id, "encrypted_content": "sig",
        "content": parts("reasoning_text", texts), "summary": parts("summary_text", summaries),
    })
}

/// Some services send the thoughts only with the end of the item, or only a part of them before.
#[test]
fn the_end_of_a_thought_has_the_parts_that_are_missing() {
    let whole = thought("rs_1", &["I think"], &["Short", "Shorter"]);
    let texts = |events: &[Value]| {
        let contents = stream(events).contents();
        let bodies = contents.iter().filter_map(Content::as_reasoning);
        let texts = bodies
            .filter_map(|it| it.text.clone())
            .filter(|it| !it.is_empty());
        texts.collect::<Vec<_>>()
    };
    let start = added(&thought("rs_1", &[], &[]));
    let complete = contents(json!([whole]));
    let complete = complete.iter().filter_map(Content::as_reasoning);
    let complete: String = complete.filter_map(|it| it.text.clone()).collect();
    for pieces in [
        vec![],
        vec![delta("reasoning_text", "rs_1", "I think")],
        vec![delta("reasoning_text", "rs_1", "I th")],
        vec![
            delta("reasoning_text", "rs_1", "I think"),
            delta("reasoning_summary_text", "rs_1", "Short"),
        ],
    ] {
        let mut events = vec![start.clone()];
        events.extend(pieces);
        events.push(done(&whole));
        assert_eq!(texts(&events).concat(), complete);
    }
}

/// The titles of citations count all documents, also the ones without an address.
#[test]
fn a_document_without_an_address_keeps_its_number() {
    let search = json!({
        "type": "azure_ai_search_call_output", "id": "s_1", "call_id": "c_1",
        "output": {"get_urls": ["https://a.example/0", null, "https://a.example/2"]},
    });
    let cite = |index: u64, title: &str| {
        json!({
            "type": "response.output_text.annotation.added", "item_id": "m_1", "content_index": 0,
            "annotation_index": index,
            "annotation": {"type": "url_citation", "title": title, "url": "https://x.example"},
        })
    };
    let events = [
        added(&search),
        done(&search),
        cite(0, "doc_1"),
        cite(1, "doc_2"),
    ];
    let contents = stream(&events).contents();
    let found = contents.iter().filter_map(|it| it.annotations.as_deref());
    let found: Vec<_> = found.flatten().collect();
    let address = |index: usize| found[index].0["additional_properties"].get("get_url");
    assert_eq!(address(0), None);
    assert_eq!(address(1), Some(&json!("https://a.example/2")));
}

/// A stream of an old answer can have only its last event.
#[test]
fn a_stream_with_only_its_end_has_the_items() {
    let call = json!({
        "type": "function_call", "id": "fc_1", "call_id": "call_1", "name": "pay", "arguments": "{}",
    });
    let message = json!({
        "type": "message", "id": "m_1", "role": "assistant",
        "content": [{"type": "output_text", "text": "Done.", "annotations": []}],
    });
    let output = json!([thought("rs_1", &["I think"], &[]), call, message]);
    let end = json!({"type": "response.completed", "response": answer(output.clone())});
    let read = read_stream(body(std::slice::from_ref(&end)), context());
    let expected = whole(output);
    assert_eq!(read.answer().text(), "Done.");
    let kinds = |answer: &ChatResponse| {
        let messages = answer.messages.iter().flat_map(|it| &it.contents);
        messages
            .map(|it| it.kind.type_name().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(kinds(read.answer()), kinds(&expected));
    // With items of their own, the last event repeats them.
    let read = read_stream(body(&[added(&message), done(&message), end]), context());
    assert_eq!(read.answer().text(), "Done.");
    assert_eq!(kinds(read.answer()), ["text"]);
}
