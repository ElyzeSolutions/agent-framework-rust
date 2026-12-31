//! What a client of another service with the same API can change.

use agent_framework_core::types::{
    ChatResponseUpdate, Content, FunctionResult, JsonMap, Message, Result,
};
use agent_framework_core::{ChatClient as _, ChatOptions};
use agent_framework_openai::request::Dialect;
use agent_framework_openai::response::{AnswerHook, RawJson};
use agent_framework_testkit::Logs;
use http::StatusCode;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU32, Ordering};

use crate::requests::{Service, builder, hello, open, run};

struct TextOnly;

impl Dialect for TextOnly {
    fn takes_rich_output(&self) -> bool {
        false
    }

    fn service_tool(&self, mut tool: JsonMap) -> Result<JsonMap> {
        tool.insert("seen".to_owned(), true.into());
        Ok(tool)
    }
}

#[test]
fn a_service_can_take_only_text_from_a_tool() {
    let builder = builder().model("m").api_key("k").dialect(TextOnly);
    let client = builder.build().unwrap();
    let output = |result: FunctionResult| {
        let message = Message::tool(vec![Content::from(result)]);
        let request = agent_framework_core::ChatRequest::new(vec![message], ChatOptions::default());
        client.prepare(&request).unwrap().input[0]["output"].clone()
    };
    let with = |result: Value| FunctionResult {
        call_id: "c".into(),
        result: Some(result),
        ..FunctionResult::default()
    };
    assert_eq!(output(with(json!(null))), "");
    assert_eq!(output(with(json!([]))), "");
    assert_eq!(output(with(json!("text"))), "text");
    assert_eq!(output(with(json!([{"é": 1}]))), "[{\"\\u00e9\": 1}]");
    let parts = json!([{"type": "input_text", "text": "a"}]);
    let text = output(with(parts.clone()));
    // The order of the keys is open.
    assert_eq!(
        serde_json::from_str::<Value>(text.as_str().unwrap()).unwrap(),
        parts
    );
    let logs = Logs::start();
    let image = Content::uri("https://x.test/a.png", Some("image/png")).unwrap();
    let mut result = with(json!("see the image"));
    result.items = Some(vec![Content::text("see the image"), image]);
    assert_eq!(output(result), "see the image");
    let [warning] = <[_; 1]>::try_from(logs.warnings()).unwrap();
    assert!(!warning.contains("x.test"), "{warning}");
}

#[test]
fn a_service_sees_the_tools_of_the_open_options() {
    let client = builder().model("m").api_key("k").dialect(TextOnly);
    let client = client.build().unwrap();
    let tools = json!([{"type": "web_search"}]);
    let sent = |options| client.prepare(&hello(open(options))).unwrap().to_json();
    let body = sent(json!({"tools": tools})).unwrap();
    assert_eq!(body["tools"], json!([{"type": "web_search", "seen": true}]));
    // The program wrote the rest of the body itself. It goes out as it is.
    let body = sent(json!({"extra_body": {"tools": tools}})).unwrap();
    assert_eq!(body["tools"], tools);
}

/// Counts the events of its own answer.
#[derive(Debug, Default)]
struct Counter(AtomicU32);

impl AnswerHook for Counter {
    fn update(&self, _: &RawJson, update: &mut ChatResponseUpdate) -> Result<()> {
        let count = self.0.fetch_add(1, Ordering::Relaxed);
        update.contents.push(Content::text(count.to_string()));
        Ok(())
    }
}

#[test]
fn each_answer_has_its_own_hook() {
    let done =
        json!({"type": "response.completed", "response": {"id": "r", "status": "completed"}});
    let started = json!({"type": "response.created", "response": {"id": "r"}});
    let text = format!("data: {started}\n\ndata: {done}\n\n");
    let service = Service::with_text(StatusCode::OK, text);
    let builder = builder().model("m").transport(service);
    let builder = builder.answer_hook(Counter::default).provider("other");
    let client = builder.build().unwrap();
    assert_eq!(client.info().provider.as_ref(), "other");
    assert_eq!(client.service().provider, "other");
    for _ in 0..2 {
        let answer = client.respond(hello(ChatOptions::default())).finish();
        assert_eq!(run(answer).unwrap().text(), "01");
    }
}
