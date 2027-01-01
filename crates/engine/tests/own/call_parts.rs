//! Which parts of a stream belong to one call. A provider can use a `call_id` again, and it can say a finished call again.

use std::time::{Duration, Instant};

use agent_framework_core::types::{Content, FunctionCall, JsonMap, MergeMode};
use agent_framework_core::{Session, Tool, ToolContext};
use agent_framework_testkit::{FakeClient, Play, contents, options, say, update};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

type Seen = Arc<Mutex<Vec<Value>>>;

/// A tool that keeps its arguments.
fn records(name: &str) -> (Tool, Seen) {
    let seen = Seen::default();
    let keep = Arc::clone(&seen);
    let schema = json!({"type": "object"});
    let tool = Tool::with_schema(
        name,
        "",
        schema,
        move |arguments: JsonMap, _: ToolContext| {
            keep.lock().unwrap().push(Value::Object(arguments));
            async { "ok" }
        },
    );
    (tool, seen)
}

fn part(name: &str, arguments: &str) -> Content {
    Content::function_call("same", name, arguments)
}

fn with_id(mut content: Content) -> Content {
    content.as_function_call_mut().unwrap().id = Some("own".to_owned());
    content
}

/// Sends these parts, one update each. The answer is what the tool got, and the calls that the reader has at the end.
async fn run(parts: Vec<Content>) -> (Vec<Value>, Vec<FunctionCall>) {
    let (tool, seen) = records("work");
    let updates: Vec<_> = parts.into_iter().map(|part| update(vec![part])).collect();
    let client = FakeClient::new([updates]).then(say("done"));
    let played = Play::new(&client, options(&[tool]))
        .session(&Session::new())
        .stream()
        .await;
    let calls = contents(&played.response().messages);
    let calls = calls.into_iter().filter_map(Content::as_function_call);
    let calls = calls.cloned().collect();
    let mut seen = seen.lock().unwrap().clone();
    seen.sort_by_key(Value::to_string);
    (seen, calls)
}

#[tokio::test]
async fn arguments_behind_complete_ones_are_a_second_call() {
    let cases = [
        vec![part("work", r#"{"a":1}"#), part("work", r#"{"a":2}"#)],
        // Each call starts with its name and has its arguments in the next parts.
        vec![
            part("work", ""),
            part("", r#"{"a""#),
            part("", ":1}"),
            part("work", ""),
            part("", r#"{"a""#),
            part("", ":2}"),
        ],
        vec![
            part("work", r#"{"a":"#),
            part("", "1}"),
            part("work", r#"{"a":"#),
            part("work", "2}"),
        ],
    ];
    for parts in cases {
        let text = format!("{parts:?}");
        let (seen, calls) = run(parts).await;
        assert_eq!(seen, [json!({"a": 1}), json!({"a": 2})], "{text}");
        assert_eq!(calls.len(), 2, "{text}");
        assert_ne!(calls[0].id, calls[1].id);
        assert!(calls.iter().all(|call| call.name == "work"));
        assert!(calls.iter().all(|call| call.call_id == "same"));
    }
}

/// Some services end a call with a part that has all of it.
#[tokio::test]
async fn a_finished_call_that_comes_again_is_one_call() {
    let whole = || part("work", r#"{"a": 1}"#);
    let cases = [
        vec![
            part("work", ""),
            part("", r#"{"a""#),
            part("", ":1}"),
            whole(),
            whole(),
        ],
        vec![whole(), whole().with_merge_mode(MergeMode::Replace)],
        vec![with_id(whole()), with_id(whole())],
        vec![
            part("work", r#"{"a""#),
            whole().with_merge_mode(MergeMode::Replace),
        ],
    ];
    for parts in cases {
        let text = format!("{parts:?}");
        let (seen, calls) = run(parts).await;
        assert_eq!(seen, [json!({"a": 1})], "{text}");
        assert_eq!(calls.len(), 1, "{text}");
        assert_eq!(Value::Object(calls[0].arguments_map()), json!({"a": 1}));
    }
}

/// A first part that has only the name is no finished call, whatever form the arguments behind it have.
#[tokio::test]
async fn a_name_alone_and_then_an_object_are_one_call() {
    let map = json!({"a": 2}).as_object().cloned().unwrap();
    let object = || Content::function_call("same", "work", map.clone());
    let mut without = part("work", "");
    without.as_function_call_mut().unwrap().arguments = None;
    for first in [part("work", ""), without] {
        let (seen, calls) = run(vec![first, object()]).await;
        assert_eq!(seen, [json!({"a": 2})]);
        assert_eq!(calls.len(), 1);
        assert_eq!(Value::Object(calls[0].arguments_map()), json!({"a": 2}));
    }
    // An object behind a complete object is another call.
    let (seen, calls) = run(vec![object(), object()]).await;
    assert_eq!((seen.len(), calls.len()), (2, 2));
}

/// A bracket or a quote in a text is no end of the arguments.
#[tokio::test]
async fn a_text_with_brackets_does_not_end_the_arguments() {
    let whole = r#"{"a":"}\"{","b":[{}]}"#;
    let parts = whole.char_indices().map(|(place, letter)| {
        let name = if place == 0 { "work" } else { "" };
        part(name, &letter.to_string())
    });
    let (seen, calls) = run(parts.collect()).await;
    assert_eq!(seen, [json!({"a": "}\"{", "b": [{}]})]);
    assert_eq!(calls.len(), 1);
}

/// What does not look like a new start stays with its call, so broken arguments never become a call of their own.
#[tokio::test]
async fn a_rest_behind_the_end_starts_no_call() {
    let (seen, calls) = run(vec![part("work", "{}"), part("", "}"), part("", " ")]).await;
    assert_eq!(calls.len(), 1);
    assert!(seen.len() <= 1);
}

#[tokio::test]
async fn long_arguments_in_small_parts_take_linear_time() {
    let mut parts = vec![part("work", r#"{"a":""#)];
    parts.extend((0..50_000).map(|_| part("", "xxxxxxxxxxxxxxxxxxxx")));
    parts.push(part("", r#""}"#));
    let started = Instant::now();
    let (seen, _) = run(parts).await;
    assert_eq!(seen[0]["a"].as_str().unwrap().len(), 1_000_000);
    assert!(started.elapsed() < Duration::from_secs(10));
}

/// A service that never stops behind the end of a long call costs no new reading of the long text for each part.
#[tokio::test]
async fn many_parts_behind_long_arguments_take_linear_time() {
    let long = format!(r#"{{"a":"{}"}}"#, "x".repeat(1_000_000));
    let mut parts = vec![with_id(part("work", &long))];
    parts.extend((0..10_000).map(|_| with_id(part("", "{}"))));
    let started = Instant::now();
    let (_, calls) = run(parts).await;
    assert_eq!(calls.len(), 1);
    assert!(started.elapsed() < Duration::from_secs(10));
}
