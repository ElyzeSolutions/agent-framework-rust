//! The events of a stream, as the service sends them, and all that a reader sees.

use agent_framework_core::types::{ChatResponse, ChatResponseUpdate, Content, ContentKind, Result};
use agent_framework_core::{ChatClient as _, ChatRequest, Delivery};
use futures_util::StreamExt as _;
use http::StatusCode;
use serde_json::{Value, json};

use crate::answers::set;
use crate::requests::{Service, client_of, run};

pub(super) const CREATED: i64 = 1_741_892_091;
pub(super) const TIME: &str = "2025-03-13T18:54:51";

/// The answer inside of an event.
pub(super) fn answer(id: &str, status: &str, output: Value) -> Value {
    json!({
        "id": id,
        "object": "response",
        "created_at": CREATED,
        "status": status,
        "error": null,
        "incomplete_details": null,
        "model": "gpt-4o-mini-2024-07-18",
        "output": output,
        "usage": null,
    })
}

/// An event about the whole answer.
pub(super) fn about(kind: &str, answer: Value) -> Value {
    json!({"type": format!("response.{kind}"), "response": answer})
}

/// The last event, with the numbers of tokens.
pub(super) fn completed(id: &str, output: Value, [input, out]: [i64; 2]) -> Value {
    let mut answer = answer(id, "completed", output);
    let usage = json!({"input_tokens": input, "output_tokens": out, "total_tokens": input + out});
    set(&mut answer, json!({"usage": usage}));
    about("completed", answer)
}

/// An event about one item of the output.
pub(super) fn at(kind: &str, index: usize, fields: Value) -> Value {
    let mut event = json!({"type": format!("response.{kind}"), "output_index": index});
    set(&mut event, fields);
    event
}

/// A message of the model with this text, in the way in which it arrives.
pub(super) fn message(id: &str, index: usize, letters: &[&str]) -> (Vec<Value>, Value) {
    let text = letters.concat();
    let part = |text: &str| json!({"type": "output_text", "text": text, "annotations": []});
    let item = |status: &str, content: Value| json!({"type": "message", "id": id, "status": status, "role": "assistant", "content": content});
    let in_part = |kind: &str, field: &str, value: Value| {
        let mut event = at(kind, index, json!({"item_id": id, "content_index": 0}));
        set(&mut event, json!({field: value}));
        event
    };
    let done = item("completed", json!([part(&text)]));
    let mut events = vec![
        at(
            "output_item.added",
            index,
            json!({"item": item("in_progress", json!([]))}),
        ),
        in_part("content_part.added", "part", part("")),
    ];
    let letters = letters.iter();
    events.extend(letters.map(|letters| in_part("output_text.delta", "delta", json!(letters))));
    events.extend([
        in_part("output_text.done", "text", json!(text)),
        in_part("content_part.done", "part", part(&text)),
        at("output_item.done", index, json!({"item": done})),
    ]);
    (events, done)
}

/// What a program sees of a stream.
pub(super) struct Seen {
    pub(super) body: Value,
    pub(super) updates: Vec<ChatResponseUpdate>,
    pub(super) end: Result<ChatResponse>,
}

impl Seen {
    pub(super) fn answer(&self) -> &ChatResponse {
        self.end.as_ref().unwrap()
    }

    /// The text as it came, letter by letter.
    pub(super) fn text(&self) -> String {
        let updates = self.updates.iter();
        updates.map(ChatResponseUpdate::text).collect()
    }

    /// The parts of all updates that this function takes.
    pub(super) fn parts<'a, T>(&'a self, pick: impl Fn(&'a ContentKind) -> Option<T>) -> Vec<T> {
        let contents = self.updates.iter().flat_map(|update| &update.contents);
        contents.filter_map(|content| pick(&content.kind)).collect()
    }
}

/// Sends the request over the whole client and reads these events to their end.
pub(super) fn stream(events: &[Value], request: ChatRequest) -> Seen {
    let service = Service::with_text(StatusCode::OK, crate::answers::body(events));
    let client = client_of(&service);
    let (updates, end) = run(async {
        let mut stream = client.respond(request.with_delivery(Delivery::Streamed));
        let mut updates = Vec::new();
        while let Some(Ok(update)) = stream.next().await {
            updates.push(update);
        }
        (updates, stream.finish().await)
    });
    Seen {
        body: service.body(),
        updates,
        end,
    }
}

/// Sends the request and reads this whole answer. Gives the body of the request too.
pub(super) fn whole(answer: &Value, request: ChatRequest) -> (Value, ChatResponse) {
    let service = Service::with(StatusCode::OK, answer);
    let request = request.with_delivery(Delivery::Whole);
    let answer = crate::requests::send(&client_of(&service), request).unwrap();
    (service.body(), answer)
}

/// The contents of the only message.
pub(super) fn contents(answer: &ChatResponse) -> &[Content] {
    let [message] = &answer.messages[..] else {
        panic!("{answer:?}")
    };
    &message.contents
}
