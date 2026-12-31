//! Bodies of the service, and what the client makes of them.

use agent_framework_core::types::{ChatResponse, ChatResponseUpdate, Content, Error, Result};
use agent_framework_openai::response::{AnswerContext, read_body, read_events};
use agent_framework_transport::Body;
use futures_util::StreamExt as _;
use serde_json::{Value, json};

/// The context of a new request of a client with the model `test-model`.
pub fn context() -> AnswerContext {
    let mut context = AnswerContext::default();
    context.model = Some("test-model".into());
    context
}

/// The context of a client with a tool that runs shell commands on this machine.
pub fn with_local_shell() -> AnswerContext {
    let mut context = context();
    context.local_shell = Some("local_shell".into());
    context
}

/// The name of the header is as Azure writes it.
pub fn with_served_model(model: &'static str) -> AnswerContext {
    let mut context = context();
    let model = http::HeaderValue::from_static(model);
    context.headers.insert("x-ms-served-model", model);
    context
}

/// An answer with this output.
pub fn answer(output: Value) -> Value {
    with(json!({"output": output}))
}

/// An answer without output, with these fields.
pub fn with(fields: Value) -> Value {
    let mut answer = json!({
        "id": "test-id",
        "model": "test-model",
        "created_at": 1_000_000_000,
        "status": "completed",
        "metadata": {},
        "output": [],
        "usage": null,
        "conversation": null,
    });
    set(&mut answer, fields);
    answer
}

/// Sets fields of an object.
pub fn set(object: &mut Value, fields: Value) {
    let Value::Object(fields) = fields else {
        panic!("{fields}")
    };
    object.as_object_mut().unwrap().extend(fields);
}

pub fn read(answer: &Value, context: &AnswerContext) -> Result<ChatResponse> {
    read_body(answer.to_string().as_bytes(), context)
}

/// Reads a whole answer with this output.
pub fn whole(output: Value) -> ChatResponse {
    read(&answer(output), &context()).unwrap()
}

/// The contents of a whole answer with one message.
pub fn contents(output: Value) -> Vec<Content> {
    only_message(whole(output))
}

pub fn only_message(answer: ChatResponse) -> Vec<Content> {
    let [message] = <[_; 1]>::try_from(answer.messages).unwrap();
    message.contents
}

/// The body of a stream.
pub fn body(events: &[Value]) -> String {
    let event = |event: &Value| {
        let name = event["type"].as_str().unwrap_or_default();
        format!("event: {name}\ndata: {event}\n\n")
    };
    events.iter().map(event).collect()
}

/// All that a reader of a stream sees.
pub struct Read {
    pub updates: Vec<ChatResponseUpdate>,
    pub end: Result<ChatResponse>,
}

impl Read {
    pub fn answer(&self) -> &ChatResponse {
        self.end.as_ref().unwrap()
    }

    pub fn error(&self) -> &Error {
        self.end.as_ref().unwrap_err()
    }

    /// The contents of the answer when it has one message.
    pub fn contents(&self) -> Vec<Content> {
        only_message(self.answer().clone())
    }
}

/// Runs a future to its end.
pub fn run<F: Future>(future: F) -> F::Output {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build();
    let limit = std::time::Duration::from_secs(20);
    let limited = async { tokio::time::timeout(limit, future).await };
    runtime.unwrap().block_on(limited).expect("the test hangs")
}

/// Reads a body in one part.
pub fn read_stream(body: impl Into<bytes::Bytes>, context: AnswerContext) -> Read {
    read_parts(Body::full(body), context)
}

pub fn read_parts(body: Body, context: AnswerContext) -> Read {
    run(async {
        let mut stream = read_events(body, context);
        let mut updates = Vec::new();
        while let Some(Ok(update)) = stream.next().await {
            updates.push(update);
        }
        let end = stream.finish().await;
        Read { updates, end }
    })
}

/// Reads these events and the end of an answer. The updates have no update for the end.
pub fn stream(events: &[Value]) -> Read {
    stream_with(events, context())
}

pub fn stream_with(events: &[Value], context: AnswerContext) -> Read {
    let mut events = events.to_vec();
    let end = json!({"type": "response.completed", "response": {"status": "completed"}});
    events.push(end);
    let mut read = read_stream(body(&events), context);
    if read.end.is_ok() {
        read.updates.pop();
    }
    assert!(read.end.is_err() || read.updates.len() == events.len() - 1);
    read
}

/// The update of the last of these events.
pub fn last_update(events: &[Value]) -> ChatResponseUpdate {
    let mut read = stream(events);
    read.end.unwrap();
    read.updates.pop().unwrap()
}

/// The update of one event.
pub fn update(event: Value) -> ChatResponseUpdate {
    last_update(&[event])
}

pub fn added(item: &Value) -> Value {
    json!({"type": "response.output_item.added", "output_index": 0, "item": item})
}

pub fn done(item: &Value) -> Value {
    json!({"type": "response.output_item.done", "output_index": 0, "item": item})
}

/// The next letters of a text, a refusal or another part of the answer.
pub fn delta(kind: &str, item_id: &str, delta: &str) -> Value {
    let mut event = place(item_id);
    set(
        &mut event,
        json!({"type": format!("response.{kind}.delta"), "delta": delta}),
    );
    event
}

/// The whole text of a part, in the field of its type.
pub fn whole_part(kind: &str, item_id: &str, field: &str, text: &str) -> Value {
    let mut event = place(item_id);
    set(
        &mut event,
        json!({"type": format!("response.{kind}.done"), field: text}),
    );
    event
}

fn place(item_id: &str) -> Value {
    json!({"item_id": item_id, "output_index": 0, "content_index": 0, "summary_index": 0})
}

/// The one content of an update.
pub fn only(contents: &[Content]) -> &Content {
    let [content] = contents else {
        panic!("{contents:?}")
    };
    content
}

/// The names of the types.
pub fn types(contents: &[Content]) -> Vec<&str> {
    contents.iter().map(|it| it.kind.type_name()).collect()
}

/// The JSON of a content.
pub fn to_json(content: &Content) -> Value {
    Value::Object(content.to_json())
}

/// The properties without those of the namespace `core`.
pub fn props(content: &Content) -> Value {
    let mut props = content.additional_properties.clone();
    props.remove("core");
    Value::Object(props)
}
