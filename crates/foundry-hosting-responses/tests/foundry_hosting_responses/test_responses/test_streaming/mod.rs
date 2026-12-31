//! Answers as events.

mod calls;
mod late_sources;
mod sources;
mod usage;

use agent_framework_core::types::{AgentResponseUpdate, Content, MergeMode};
use agent_framework_foundry_hosting_responses::testkit::new_id;
use agent_framework_testkit::{Act, agent_update};
use serde_json::{Value, json};

use crate::support::cites::{update, url_of};
use crate::support::{Caller, Reply, agent, call, content, host, parse_with, says, stream, text};
use crate::support::{of_type, types};

const DIVERGENT: &str =
    "Cannot project a divergent replacement text snapshot onto an append-only Responses stream.";

async fn read(act: Act) -> Reply {
    Caller::local(host(&agent(act))).say("Hello", true).await
}

/// The new text in each event of this type.
fn deltas(reply: &Reply, kind: &str) -> Vec<String> {
    let events = reply.events_of(&format!("response.{kind}.delta"));
    let texts = events
        .iter()
        .map(|event| event["delta"].as_str().unwrap().to_owned());
    texts.collect()
}

fn count(reply: &Reply, kind: &str) -> usize {
    reply.events_of(kind).len()
}

/// The text of each part that ended.
fn ended(reply: &Reply) -> Vec<Value> {
    let events = reply.events_of("response.output_text.done").into_iter();
    events.map(|event| event["text"].clone()).collect()
}

fn with_mode(mut content: Content, mode: MergeMode) -> Content {
    content.merge_mode = Some(mode);
    content
}

#[tokio::test]
async fn test_parse_input_options_forwarded() {
    let agent = says("ok");
    let caller = Caller::local(parse_with(host(&agent), super::settings));
    let more = json!({
        "temperature": 0.5, "top_p": 0.9, "max_output_tokens": 1024, "parallel_tool_calls": true,
    });
    caller.say_with("Hello", true, more).await.complete();
    super::assert_settings(&agent, true);
}

#[tokio::test]
async fn test_basic_text_streaming() {
    let reply = read(stream(vec![vec![text("Hello ")], vec![text("world!")]])).await;
    let events = reply.events();
    let types = types(&events);
    assert_eq!(types[..2], ["response.created", "response.in_progress"]);
    assert_eq!(types.last(), Some(&"response.completed"));
    assert_eq!(deltas(&reply, "output_text"), ["Hello ", "world!"]);
    assert_eq!(ended(&reply), ["Hello world!"]);
    let numbers = events.iter().map(|event| &event["sequence_number"]);
    assert!(
        numbers.eq((0..events.len())
            .map(|number| json!(number))
            .collect::<Vec<_>>()
            .iter())
    );
}

#[tokio::test]
async fn test_text_snapshot_emits_only_missing_delta() {
    let reply = read(stream(vec![
        vec![with_mode(text("Hello "), MergeMode::Append)],
        vec![with_mode(text("Hello world"), MergeMode::Replace)],
    ]))
    .await;
    assert_eq!(deltas(&reply, "output_text"), ["Hello ", "world"]);
    assert_eq!(ended(&reply), ["Hello world"]);
}

/// A part of an item at the provider.
fn part(kind: &str, item: &str, number: (&str, i64), text: &str, mode: &str) -> Content {
    let (name, number) = number;
    let mut part = json!({
        "type": kind, "text": text, "merge_mode": mode,
        "additional_properties": {"openai": {"item_id": item, name: number}},
    });
    if kind == "text_reasoning" {
        part["id"] = json!(item);
    }
    content(part)
}

#[tokio::test]
async fn test_indexed_responses_parts_keep_snapshots_and_late_citations_separate() {
    let (thought, message) = (new_id("rs", ""), new_id("msg", ""));
    let mut updates: Vec<AgentResponseUpdate> = Vec::new();
    for (number, text) in ["First.", "Second."].into_iter().enumerate() {
        let number = ("summary_index", i64::try_from(number).unwrap());
        for mode in ["append", "replace"] {
            let part = part("text_reasoning", &thought, number, text, mode);
            updates.push(agent_update(None, vec![part]));
        }
    }
    updates.push(agent_update(
        None,
        vec![content(json!({
            "type": "text_reasoning", "id": thought, "protected_data": "opaque",
            "additional_properties": {"openai": {"item_id": thought}},
        }))],
    ));
    let mut say = |number: i64, text: &str, mode: &str| {
        let part = part("text", &message, ("content_index", number), text, mode);
        updates.push(agent_update(Some("msg"), vec![part]));
    };
    say(0, "First ", "append");
    say(1, "Second answer.", "append");
    say(0, "answer.", "append");
    say(0, "First answer.", "replace");
    say(1, "Second answer.", "replace");
    // The source of the first part comes after the second one began.
    let mut late = part("text", &message, ("content_index", 0), "", "append");
    let mut note = serde_json::to_value(crate::support::cites::url_note(0, 5)).unwrap();
    note["url"] = json!("https://example.com/");
    note["title"] = json!("Source");
    late.annotations = Some(vec![serde_json::from_value(note).unwrap()]);
    updates.push(agent_update(Some("msg"), vec![late]));

    let reply = read(Act::Stream(updates)).await;
    let output = reply.output();
    assert_eq!(types(&output), ["reasoning", "message"]);
    assert_eq!(output[0]["encrypted_content"], "opaque");
    let citation = url_of("https://example.com/", "Source", 0, 5);
    assert_eq!(output[1]["content"][0]["annotations"], json!([citation]));
    assert_eq!(output[1]["content"][1]["annotations"], json!([]));
    let lists = [
        (
            "reasoning_summary_text",
            "summary_index",
            &output[0]["summary"],
            ["First.", "Second."],
        ),
        (
            "output_text",
            "content_index",
            &output[1]["content"],
            ["First answer.", "Second answer."],
        ),
    ];
    for (kind, name, parts, expected) in lists {
        for (number, text) in expected.into_iter().enumerate() {
            assert_eq!(parts[number]["text"], text);
            let of_part = |kind: String| {
                let events = reply.events_of(&kind).into_iter();
                events.filter(move |event| event[name] == number)
            };
            let pieces = of_part(format!("response.{kind}.delta"));
            let pieces: String = pieces
                .map(|it| it["delta"].as_str().unwrap().to_owned())
                .collect();
            assert_eq!(pieces, text);
            let whole: Vec<_> = of_part(format!("response.{kind}.done")).collect();
            assert_eq!(whole.len(), 1);
            assert_eq!(whole[0]["text"], text);
        }
    }
    let notes = reply.events_of("response.output_text.annotation.added");
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0]["content_index"], 0);
    assert_eq!(notes[0]["annotation"], citation);
}

#[tokio::test]
async fn test_divergent_or_shrinking_text_snapshot_fails_stream() {
    for replacement in ["Goodbye", "Hello"] {
        for has_number in [false, true] {
            let say = |text: &str, mode: &str| {
                if has_number {
                    return part("text", "msg_test", ("content_index", 0), text, mode);
                }
                content(json!({"type": "text", "text": text, "merge_mode": mode}))
            };
            let updates = vec![
                vec![say("Hello world", "append")],
                vec![say(replacement, "replace")],
            ];
            let reply = read(stream(updates)).await;
            assert_eq!(deltas(&reply, "output_text"), ["Hello world"]);
            assert_eq!(ended(&reply), ["Hello world"]);
            reply.assert_failure("server_error", DIVERGENT);
        }
    }
}

#[tokio::test]
async fn test_alternating_text_and_function_call() {
    let reply = read(stream(vec![
        vec![text("Let me ")],
        vec![text("search...")],
        vec![call("call_1", "search", json!("{\"q\":"))],
        vec![call("call_1", "search", json!(" \"x\"}"))],
        vec![text("Found ")],
        vec![text("it!")],
    ]))
    .await;
    reply.complete();
    assert_eq!(deltas(&reply, "output_text").len(), 4);
    assert_eq!(deltas(&reply, "function_call_arguments").len(), 2);
    assert_eq!(count(&reply, "response.output_item.added"), 3);
    assert_eq!(count(&reply, "response.output_item.done"), 3);
    assert_eq!(ended(&reply), ["Let me search...", "Found it!"]);
    assert_eq!(calls::arguments(&reply), ["{\"q\": \"x\"}"]);
}

#[tokio::test]
async fn test_reasoning_then_text_streaming() {
    let id = "rs_576d207b35d96b3200pkcXkMwXAij920Wcv7WhRXiMPiLdOA63";
    let think = |text: &str, secret: Value| {
        vec![content(json!({
            "type": "text_reasoning", "id": id, "text": text, "protected_data": secret,
        }))]
    };
    let reply = read(stream(vec![
        think("Let me ", Value::Null),
        think("think...", Value::Null),
        think("", json!("encrypted-reasoning")),
        vec![text("The answer ")],
        vec![text("is 42")],
    ]))
    .await;
    reply.complete();
    assert_eq!(count(&reply, "response.output_item.added"), 2);
    assert_eq!(deltas(&reply, "output_text").len(), 2);
    assert_eq!(ended(&reply), ["The answer is 42"]);
    let done = reply.events_of("response.output_item.done");
    assert_eq!(done.len(), 2);
    assert_eq!(done[0]["item"]["type"], "reasoning");
    assert_eq!(done[0]["item"]["id"], id);
    assert_eq!(done[0]["item"]["encrypted_content"], "encrypted-reasoning");
}

#[tokio::test]
async fn test_empty_streaming() {
    let reply = read(stream(vec![])).await;
    let expected = [
        "response.created",
        "response.in_progress",
        "response.completed",
    ];
    assert_eq!(types(&reply.events()), expected);
}

#[tokio::test]
async fn test_mixed_contents_in_single_update() {
    let call = call("call_1", "search", json!("{\"q\": \"test\"}"));
    let reply = read(stream(vec![vec![text("Let me search"), call]])).await;
    assert_eq!(deltas(&reply, "output_text"), ["Let me search"]);
    assert_eq!(ended(&reply), ["Let me search"]);
    assert_eq!(deltas(&reply, "function_call_arguments").len(), 1);
    assert_eq!(calls::arguments(&reply).len(), 1);
}

#[tokio::test]
async fn test_computer_call_streaming_emits_complete_items_once() {
    let actions = json!([{"type": "scroll", "scroll_y": 100}, {"type": "screenshot"}]);
    let checks = json!([{"id": "check-stream"}]);
    let call = content(json!({
        "type": "computer_tool_call", "id": format!("cu_{}", "a".repeat(32)), "call_id": "call-stream",
        "actions": actions, "pending_safety_checks": checks,
    }));
    let url = "https://example.com/screenshot.png";
    let result = content(json!({
        "type": "computer_tool_result", "call_id": "call-stream", "acknowledged_safety_checks": checks,
        "screenshot": {"type": "uri", "uri": url, "media_type": "image/png"},
    }));
    let mut act = vec![
        agent_update(None, vec![call.clone()]),
        agent_update(None, vec![call]),
    ];
    act.push(update(
        agent_framework_core::types::Role::TOOL,
        None,
        vec![result],
    ));
    let reply = read(Act::Stream(act)).await;
    let items = |kind: &str| {
        let events = reply.events_of(kind).into_iter();
        events
            .map(|event| event["item"].clone())
            .collect::<Vec<_>>()
    };
    let expected = ["computer_call", "computer_call_output"];
    assert_eq!(types(&items("response.output_item.added")), expected);
    let done = items("response.output_item.done");
    assert_eq!(types(&done), expected);
    let id = done[0]["id"].as_str().unwrap();
    assert!(agent_framework_foundry_hosting_responses::testkit::is_valid_id(id));
    assert_eq!(done[0]["actions"], actions);
    assert_eq!(done[0]["pending_safety_checks"], checks);
    assert_eq!(done[1]["call_id"], "call-stream");
    assert_eq!(done[1]["output"]["image_url"], url);
    assert_eq!(done[1]["acknowledged_safety_checks"], checks);
    assert_eq!(of_type(&reply.output(), "computer_call").len(), 1);
}
