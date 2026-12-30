//! A long stream takes a time that grows with its length, not with the square of it.

use std::time::{Duration, Instant};

use agent_framework_types::{
    ChatResponse, ChatResponseUpdate, CodeInterpreterCall, Content, FunctionCall,
};

const PARTS: usize = 100_000;

/// Copying the text so far for each part would move about 250 gigabytes and take minutes.
const LIMIT: Duration = Duration::from_secs(20);

const PART: &str = "a text of about fifty letters, as a model gives it";

fn joined(part: impl Fn(usize) -> Content) -> Vec<Content> {
    let start = Instant::now();
    let updates = (0..PARTS).map(|number| ChatResponseUpdate::new(vec![part(number)]));
    let mut response = ChatResponse::from_updates(updates).unwrap();
    assert!(start.elapsed() < LIMIT, "{:?}", start.elapsed());
    response.messages.remove(0).contents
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
