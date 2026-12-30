//! The output items: their final form, and the events that build them.

use serde_json::{Map, Value, json};

use super::Stream;
use crate::answer::{Arguments, Call, Item, Pieces, Reasoning};

/// The item as it is at the end. `status` is the state of a message or a call.
pub(crate) fn finished(item: &Item, answer: usize, index: usize, status: &str) -> Value {
    match item {
        Item::Text(text) => message(
            &format!("msg_{answer}_{index}"),
            status,
            &text_part(&text.whole(), &[]),
        ),
        Item::CitedText(cited) => message(
            &format!("msg_{answer}_{index}"),
            status,
            &text_part(&cited.text.whole(), &cited.citations),
        ),
        Item::Refusal(text) => message(
            &format!("msg_{answer}_{index}"),
            status,
            &json!({"type": "refusal", "refusal": text.whole()}),
        ),
        Item::Reasoning(reasoning) => reasoning_item(reasoning, answer, index),
        Item::Call(call) => call_item(
            call,
            answer,
            index,
            &call.arguments.parts().concat(),
            status,
        ),
        Item::Hosted(fields) => hosted_item(fields, answer, index),
    }
}

/// Adds the events of the item to the stream. `done` is the finished item.
pub(crate) fn play(item: &Item, done: &Value, answer: usize, index: usize, stream: &mut Stream) {
    match item {
        Item::Text(text) => play_message(done, text, &[], index, stream),
        Item::CitedText(cited) => play_message(done, &cited.text, &cited.citations, index, stream),
        Item::Refusal(text) => play_refusal(done, text, index, stream),
        Item::Reasoning(reasoning) => play_reasoning(done, reasoning, index, stream),
        Item::Call(call) => {
            let id = id_of(done);
            open(
                stream,
                index,
                &call_item(call, answer, index, "", "in_progress"),
            );
            play_arguments(
                "response.function_call_arguments",
                &id,
                &call.arguments,
                index,
                stream,
            );
        }
        Item::Hosted(_) => play_hosted(done, index, stream),
    }
    stream.push(
        "response.output_item.done",
        json!({"output_index": index, "item": done}),
    );
}

fn open(stream: &mut Stream, index: usize, item: &Value) {
    stream.push(
        "response.output_item.added",
        json!({"output_index": index, "item": item}),
    );
}

fn id_of(item: &Value) -> Value {
    item.get("id").cloned().unwrap_or_default()
}

fn with(item: &Value, changes: Value) -> Value {
    let mut item = item.clone();
    if let (Some(item), Value::Object(changes)) = (item.as_object_mut(), changes) {
        item.extend(changes);
    }
    item
}

fn text_part(text: &str, citations: &[Value]) -> Value {
    json!({"type": "output_text", "text": text, "annotations": citations, "logprobs": []})
}

fn message(id: &str, status: &str, part: &Value) -> Value {
    json!({"id": id, "type": "message", "role": "assistant", "status": status, "content": [part]})
}

fn play_message(
    done: &Value,
    text: &Pieces,
    citations: &[Value],
    index: usize,
    stream: &mut Stream,
) {
    let id = id_of(done);
    let at = |fields: Value| {
        with(
            &json!({"item_id": id, "output_index": index, "content_index": 0}),
            fields,
        )
    };
    open(
        stream,
        index,
        &with(done, json!({"status": "in_progress", "content": []})),
    );
    stream.push(
        "response.content_part.added",
        at(json!({"part": text_part("", &[])})),
    );
    for piece in text.parts() {
        stream.push(
            "response.output_text.delta",
            at(json!({"delta": piece, "logprobs": []})),
        );
    }
    for (number, citation) in citations.iter().enumerate() {
        let fields = at(json!({"annotation_index": number, "annotation": citation}));
        stream.push("response.output_text.annotation.added", fields);
    }
    let whole = text.whole();
    stream.push(
        "response.output_text.done",
        at(json!({"text": whole, "logprobs": []})),
    );
    stream.push(
        "response.content_part.done",
        at(json!({"part": text_part(&whole, citations)})),
    );
}

fn play_refusal(done: &Value, text: &Pieces, index: usize, stream: &mut Stream) {
    let id = id_of(done);
    let at = |fields: Value| {
        with(
            &json!({"item_id": id, "output_index": index, "content_index": 0}),
            fields,
        )
    };
    open(
        stream,
        index,
        &with(done, json!({"status": "in_progress", "content": []})),
    );
    stream.push(
        "response.content_part.added",
        at(json!({"part": {"type": "refusal", "refusal": ""}})),
    );
    for piece in text.parts() {
        stream.push("response.refusal.delta", at(json!({"delta": piece})));
    }
    let whole = text.whole();
    stream.push("response.refusal.done", at(json!({"refusal": whole})));
    stream.push(
        "response.content_part.done",
        at(json!({"part": {"type": "refusal", "refusal": whole}})),
    );
}

fn reasoning_item(reasoning: &Reasoning, answer: usize, index: usize) -> Value {
    let summary: Vec<Value> = reasoning
        .summary
        .iter()
        .map(|part| json!({"type": "summary_text", "text": part.whole()}))
        .collect();
    let mut item =
        json!({"id": format!("rs_{answer}_{index}"), "type": "reasoning", "summary": summary});
    if let Some(text) = &reasoning.text {
        item = with(
            &item,
            json!({"content": [{"type": "reasoning_text", "text": text.whole()}]}),
        );
    }
    if let Some(encrypted) = &reasoning.encrypted {
        item = with(&item, json!({"encrypted_content": encrypted}));
    }
    item
}

fn play_reasoning(done: &Value, reasoning: &Reasoning, index: usize, stream: &mut Stream) {
    let id = id_of(done);
    let mut first = json!({"id": id, "type": "reasoning", "summary": []});
    if let Some(encrypted) = &reasoning.encrypted {
        first = with(
            &first,
            json!({"encrypted_content": format!("first-{encrypted}")}),
        );
    }
    open(stream, index, &first);
    if let Some(text) = &reasoning.text {
        let at = |fields: Value| {
            with(
                &json!({"item_id": id, "output_index": index, "content_index": 0}),
                fields,
            )
        };
        stream.push(
            "response.content_part.added",
            at(json!({"part": {"type": "reasoning_text", "text": ""}})),
        );
        for piece in text.parts() {
            stream.push("response.reasoning_text.delta", at(json!({"delta": piece})));
        }
        let whole = text.whole();
        stream.push("response.reasoning_text.done", at(json!({"text": whole})));
        stream.push(
            "response.content_part.done",
            at(json!({"part": {"type": "reasoning_text", "text": whole}})),
        );
    }
    for (number, part) in reasoning.summary.iter().enumerate() {
        let at = |fields: Value| {
            with(
                &json!({"item_id": id, "output_index": index, "summary_index": number}),
                fields,
            )
        };
        let begin = at(json!({"part": {"type": "summary_text", "text": ""}}));
        stream.push("response.reasoning_summary_part.added", begin);
        for piece in part.parts() {
            stream.push(
                "response.reasoning_summary_text.delta",
                at(json!({"delta": piece})),
            );
        }
        let whole = part.whole();
        stream.push(
            "response.reasoning_summary_text.done",
            at(json!({"text": whole})),
        );
        let end = at(json!({"part": {"type": "summary_text", "text": whole}}));
        stream.push("response.reasoning_summary_part.done", end);
    }
}

fn call_item(call: &Call, answer: usize, index: usize, arguments: &str, status: &str) -> Value {
    json!({
        "id": format!("fc_{answer}_{index}"),
        "type": "function_call",
        "status": status,
        "name": call.name,
        "arguments": arguments,
        "call_id": call.id.clone().unwrap_or_else(|| format!("call_{answer}_{index}")),
    })
}

fn play_arguments(
    event: &str,
    id: &Value,
    arguments: &Arguments,
    index: usize,
    stream: &mut Stream,
) {
    let parts = arguments.parts();
    for piece in &parts {
        stream.push(
            &format!("{event}.delta"),
            json!({"item_id": id, "output_index": index, "delta": piece}),
        );
    }
    let done = json!({"item_id": id, "output_index": index, "arguments": parts.concat()});
    stream.push(&format!("{event}.done"), done);
}

fn hosted_item(fields: &Map<String, Value>, answer: usize, index: usize) -> Value {
    let mut item = json!({"id": format!("item_{answer}_{index}")});
    item = with(&item, Value::Object(fields.clone()));
    item
}

/// The states between the first and the last event of an item. An item that is not in the list has no such event.
const HOSTED_STATES: [(&str, &[&str]); 6] = [
    (
        "web_search_call",
        &["in_progress", "searching", "completed"],
    ),
    (
        "file_search_call",
        &["in_progress", "searching", "completed"],
    ),
    (
        "image_generation_call",
        &["in_progress", "generating", "completed"],
    ),
    (
        "code_interpreter_call",
        &["in_progress", "interpreting", "completed"],
    ),
    ("mcp_call", &["in_progress", "completed"]),
    ("mcp_list_tools", &["in_progress", "completed"]),
];

fn play_hosted(done: &Value, index: usize, stream: &mut Stream) {
    let id = id_of(done);
    let kind = done.get("type").and_then(Value::as_str).unwrap_or_default();
    let text = |field: &str| {
        done.get(field)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    // The service only knows what a search looked for when the item is done. No recording of a file search was found, so its
    // form follows the web search.
    let empty = match kind {
        "mcp_call" => json!({"arguments": "", "output": null}),
        "mcp_list_tools" => json!({"tools": []}),
        "code_interpreter_call" => json!({"code": "", "outputs": null}),
        "image_generation_call" => json!({"result": null}),
        "web_search_call" => json!({"action": {"type": "search"}}),
        "file_search_call" => json!({"queries": [], "results": null}),
        _ => json!({}),
    };
    let mut first = with(done, empty);
    if first.get("status").is_some() {
        first = with(&first, json!({"status": "in_progress"}));
    }
    open(stream, index, &first);
    let states = HOSTED_STATES
        .iter()
        .find(|(name, _)| *name == kind)
        .map_or(&[][..], |(_, states)| *states);
    for state in states {
        stream.push(
            &format!("response.{kind}.{state}"),
            json!({"item_id": id, "output_index": index}),
        );
        if *state == "in_progress" && kind == "mcp_call" {
            let arguments = Arguments::Text(Pieces::One(text("arguments")));
            play_arguments(
                "response.mcp_call_arguments",
                &id,
                &arguments,
                index,
                stream,
            );
        }
        if *state == "in_progress" && kind == "code_interpreter_call" {
            let code = text("code");
            let at = |fields: Value| with(&json!({"item_id": id, "output_index": index}), fields);
            stream.push(
                "response.code_interpreter_call_code.delta",
                at(json!({"delta": code})),
            );
            stream.push(
                "response.code_interpreter_call_code.done",
                at(json!({"code": code})),
            );
        }
    }
}
