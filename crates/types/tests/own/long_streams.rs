//! A long stream takes a time that grows with its length, not with the square of it.

use std::time::{Duration, Instant};

use agent_framework_types::{
    ChatResponse, ChatResponseUpdate, CodeInterpreterCall, CodeInterpreterResult, Content,
    FunctionCall, Message,
};
use serde_json::json;

const PARTS: usize = 100_000;

/// Copying the text so far for each part would move about 250 gigabytes and take minutes.
const LIMIT: Duration = Duration::from_secs(20);

const PART: &str = "a text of about fifty letters, as a model gives it";

fn joined(part: impl Fn(usize) -> Content) -> Vec<Content> {
    let update = |number| ChatResponseUpdate::new(vec![part(number)]);
    messages(update).remove(0).contents
}

fn messages(update: impl Fn(usize) -> ChatResponseUpdate) -> Vec<Message> {
    let start = Instant::now();
    let response = ChatResponse::from_updates((0..PARTS).map(update)).unwrap();
    assert!(start.elapsed() < LIMIT, "{:?}", start.elapsed());
    response.messages
}

#[test]
fn a_long_text() {
    let contents = joined(|_| Content::text(PART));
    assert_eq!(contents.len(), 1);
    assert_eq!(contents[0].as_text().unwrap().len(), PARTS * PART.len());
}

#[test]
fn a_function_call_with_long_arguments() {
    let contents = joined(|_| Content::function_call("c", "f", PART));
    assert_eq!(contents.len(), 1);
}

#[test]
fn a_long_program_of_a_code_interpreter() {
    let contents = joined(|_| {
        let inputs = Some(vec![Content::text(PART)]);
        let call_id = Some("c".to_owned());
        CodeInterpreterCall {
            call_id,
            inputs,
            status: None,
        }
        .into()
    });
    assert_eq!(contents.len(), 1);
}

#[test]
fn many_function_calls_and_texts_in_turns() {
    let contents = joined(|number| match number % 3 {
        0 => Content::error("between"),
        1 => Content::function_call(format!("c{number}"), "f", "{}"),
        // Belongs to a call far behind it.
        _ => Content::function_call("c1", "f", "{}"),
    });
    assert_eq!(contents.len(), PARTS.div_ceil(3) * 2 - 1);
}

#[test]
fn many_calls_with_the_same_call_id() {
    let contents = joined(|number| {
        let id = (number % 2 == 0).then(|| number.to_string());
        FunctionCall {
            id,
            ..FunctionCall::new("c", "f", "{}")
        }
        .into()
    });
    assert_eq!(contents.len(), PARTS / 2 + 1);
}

#[test]
fn many_messages_after_many_calls() {
    let messages = messages(|number| {
        let call = Content::function_call(format!("c{number}"), "f", "{}");
        ChatResponseUpdate {
            // The second half has a message for each call.
            message_id: Some(number.saturating_sub(PARTS / 2).to_string()),
            ..ChatResponseUpdate::new(vec![call])
        }
    });
    assert_eq!(messages.len(), PARTS / 2);
    assert_eq!(messages[0].contents.len(), PARTS / 2 + 1);
}

#[test]
fn many_parts_and_then_many_short_runs() {
    let contents = joined(|number| {
        let part = |id: usize| {
            Content::text("x").with_property("core", json!({"stream_part_id": id.to_string()}))
        };
        if number < PARTS / 2 {
            // Each part comes two times.
            part(number % (PARTS / 4))
        } else if number % 2 == 0 {
            Content::error("between")
        } else {
            part(number)
        }
    });
    assert_eq!(contents.len(), PARTS / 4 + PARTS / 2);
    assert_eq!(contents[0].as_text(), Some("xx"));
}

#[test]
fn many_outputs_of_a_code_interpreter() {
    let contents = joined(|number| {
        let output = if number % 2 == 0 {
            Content::error("an output that is not a text")
        } else {
            Content::text("x")
        };
        CodeInterpreterResult {
            call_id: Some("c".to_owned()),
            outputs: Some(vec![output]),
            status: None,
        }
        .into()
    });
    assert_eq!(contents.len(), 1);
}
